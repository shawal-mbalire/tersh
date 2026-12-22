//! A terminal session with no window and no WebKitGTK, for quick development:
//! the real PTY, emulator and key encoder, driven from the command line.
//!
//! ```text
//! just headless --type 'cat -v\n' --key ctrl+space --key enter --expect '^@'
//! ```
//!
//! Steps run in the order given. The final screen goes to stdout, timings to
//! stderr, and a step that times out exits with status 1.

use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tersh_adapters::spawn_local;
use tersh_app::{SessionOptions, Sink};
use tersh_domain::input::KeyInput;
use tersh_domain::{Config, Frame, TermEvent};

const USAGE: &str = "usage: headless [--shell PATH] [--size COLSxROWS] [--type TEXT | --key COMBO | --expect TEXT]...";
const TIMEOUT: Duration = Duration::from_secs(10);
/// Output counts as settled after this long without a new frame.
const QUIET: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Screen {
    lines: Mutex<Vec<String>>,
    last_frame: Mutex<Option<Instant>>,
}

impl Screen {
    fn text(&self) -> String {
        self.lines.lock().unwrap().join("\n").trim_end().to_string()
    }

    fn settled(&self) -> bool {
        self.last_frame
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() >= QUIET)
    }
}

impl Sink for Screen {
    fn frame(&self, frame: Frame) {
        let mut lines = self.lines.lock().unwrap();
        lines.resize(frame.rows as usize, String::new());
        for row in frame.lines {
            let mut text = String::new();
            for run in row.runs {
                while text.chars().count() < run.c as usize {
                    text.push(' ');
                }
                text.push_str(&run.t);
            }
            lines[row.y as usize] = text.trim_end().to_string();
        }
        *self.last_frame.lock().unwrap() = Some(Instant::now());
    }

    fn rich(&self, _message: serde_json::Value) {}

    fn event(&self, _event: TermEvent) {}
}

/// `ctrl+space`, `alt+h`, `enter`: the event the page would send for it.
fn key_event(combo: &str) -> KeyInput {
    let mut event = KeyInput::default();
    for part in combo.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => event.ctrl = true,
            "alt" => event.alt = true,
            "shift" => event.shift = true,
            "meta" => event.meta = true,
            "space" => event.key = " ".into(),
            "enter" => event.key = "Enter".into(),
            "tab" => event.key = "Tab".into(),
            "esc" | "escape" => event.key = "Escape".into(),
            "backspace" => event.key = "Backspace".into(),
            _ => event.key = part.into(),
        }
    }
    event
}

fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > TIMEOUT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn run() -> Result<(), String> {
    // No `--shell` means the user's login shell.
    let mut config = Config::default();
    let (mut cols, mut rows) = (80, 24);
    let mut steps = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--shell" => config.shell = Some(value),
            "--size" => {
                let (c, r) = value.split_once('x').ok_or(USAGE)?;
                cols = c.parse().map_err(|_| USAGE)?;
                rows = r.parse().map_err(|_| USAGE)?;
            }
            "--type" | "--key" | "--expect" => steps.push((flag, value)),
            _ => return Err(USAGE.into()),
        }
    }

    let screen = Arc::new(Screen::default());
    let start = Instant::now();
    let session = spawn_local(
        SessionOptions::from_config(&config, cols, rows),
        false,
        screen.clone(),
    )
    .map_err(|e| e.to_string())?;
    eprintln!("spawned       {:>8.1?}", start.elapsed());
    if !wait_for(|| !screen.text().is_empty()) {
        return Err("the shell printed nothing".into());
    }
    eprintln!("first output  {:>8.1?}", start.elapsed());
    wait_for(|| screen.settled());

    for (flag, value) in steps {
        match flag.as_str() {
            "--type" => session
                .write(value.replace("\\n", "\r"))
                .map_err(|e| e.to_string())?,
            "--key" => {
                if !session.key(&key_event(&value)).map_err(|e| e.to_string())? {
                    return Err(format!("the encoder sent nothing for {value}"));
                }
            }
            _ => {
                if !wait_for(|| screen.text().contains(&value)) {
                    return Err(format!("never saw {value:?}; screen:\n{}", screen.text()));
                }
            }
        }
    }

    std::thread::sleep(QUIET);
    wait_for(|| screen.settled());
    println!("{}", screen.text());
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("headless: {e}");
            ExitCode::FAILURE
        }
    }
}
