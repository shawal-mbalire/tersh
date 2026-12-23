//! Desktop UI adapter and composition root: one Tauri window hosting a
//! session (a canvas grid with DOM card overlays). It wires the native
//! adapters from `tersh-adapters` into the `tersh-app` use cases and exposes
//! them to the page as commands and channels.

mod boot;
mod cards;
mod cli;
mod compose;
mod environment;
mod settings;
mod updates;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tersh_app::ports::Plugin;
use tersh_app::{Session, SessionOptions, Sink};
use tersh_domain::input::{KeyInput, MouseReport};
use tersh_domain::{AppError, Code, Config, Frame, Info, Stats, TermEvent};

/// How long the window may stay hidden waiting for the page's first paint
/// before it is shown anyway (e.g. if the page failed to load).
const SHOW_TIMEOUT: Duration = Duration::from_secs(2);

/// How long after mapping the window to repaint the page a second time.
const REMAP_SETTLE: Duration = Duration::from_millis(150);

/// Length of the page's closing animation (`window-out` in styles.css).
const CLOSE_ANIMATION: Duration = Duration::from_millis(120);

/// The longest closing waits for the session to be torn down.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// Forwards session output to whichever webview channels are current. The
/// channels are swapped when the page reloads, while the shell keeps running.
/// When the shell exits, the app quits.
#[derive(Default)]
struct ChannelSink {
    channels: Mutex<Option<Channels>>,
    app: OnceLock<AppHandle>,
}

struct Channels {
    frames: Channel<Frame>,
    rich: Channel<Value>,
    events: Channel<TermEvent>,
}

impl Sink for ChannelSink {
    fn frame(&self, frame: Frame) {
        if let Some(c) = self.channels.lock().unwrap().as_ref() {
            let _ = c.frames.send(frame);
        }
    }

    fn rich(&self, message: Value) {
        if let Some(c) = self.channels.lock().unwrap().as_ref() {
            let _ = c.rich.send(message);
        }
    }

    fn event(&self, event: TermEvent) {
        let exited = matches!(event, TermEvent::Exit { .. });
        if let Some(c) = self.channels.lock().unwrap().as_ref() {
            let _ = c.events.send(event);
        }
        // Quit from here rather than waiting for the page to ask, so the
        // window closes at once (and even if the page is stuck).
        if exited {
            if let Some(app) = self.app.get() {
                close(app);
            }
        }
    }

    /// The page acknowledges each frame once drawn (`session_frame_shown`).
    fn acks_frames(&self) -> bool {
        true
    }
}

struct AppState {
    /// Every driven adapter, chosen once in [`compose`].
    adapters: compose::Adapters,
    /// The latest loaded config; replaced on reload.
    config: Mutex<Config>,
    sink: Arc<ChannelSink>,
    session: Mutex<Option<Session>>,
    /// Where to start the shell and what to type into it (from the command line, e.g. after a restart).
    launch: Mutex<cli::Launch>,
    env: environment::Environment,
    /// Whether the window has been shown (it starts hidden; see [`window_ready`]).
    shown: AtomicBool,
    /// Set once [`close`] has begun.
    closing: AtomicBool,
    started: std::time::Instant,
}

/// Commands fail with an [`AppError`], which reaches the page as its text.
type CmdResult<T> = tersh_domain::error::Result<T>;

/// Attach the page to the shell, starting it on first call.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // each argument is a named `invoke` parameter from the page
fn session_start(
    state: State<'_, AppState>,
    cols: u16,
    rows: u16,
    cell_width: u16,
    cell_height: u16,
    frames: Channel<Frame>,
    rich: Channel<Value>,
    events: Channel<TermEvent>,
) -> CmdResult<Info> {
    boot::mark("session_requested");
    *state.sink.channels.lock().unwrap() = Some(Channels { frames, rich, events });
    let mut session = state.session.lock().unwrap();
    match session.as_ref() {
        Some(existing) => {
            let _ = existing.resize(cols, rows, cell_width, cell_height);
            existing.refresh();
        },
        None => {
            let mut options = SessionOptions::from_config(&state.config.lock().unwrap(), cols, rows);
            options.cell_width = cell_width;
            options.cell_height = cell_height;
            if options.shell.is_none() {
                options.shell = state.env.shell.clone();
            }
            options.inherited_env = state.env.vars.clone();
            let launch = std::mem::take(&mut *state.launch.lock().unwrap());
            options.cwd = launch.cwd;
            let rich_enabled = state.config.lock().unwrap().rich.enabled;
            let spawned = state.adapters.sessions.launch(options, rich_enabled, state.sink.clone())?;
            if let Some(input) = launch.input {
                let _ = spawned.write(input);
            }
            *session = Some(spawned);
        },
    }
    Ok(session.as_ref().unwrap().info())
}

fn with_session<T>(state: &State<'_, AppState>, f: impl FnOnce(&Session) -> T) -> CmdResult<T> {
    match state.session.lock().unwrap().as_ref() {
        Some(session) => Ok(f(session)),
        None => Err(AppError::new(Code::NoSession, "no session")),
    }
}

#[tauri::command]
fn session_write(state: State<'_, AppState>, data: String) -> CmdResult<()> {
    with_session(&state, |s| s.write(data))?
}

#[tauri::command]
fn session_key(state: State<'_, AppState>, event: KeyInput) -> CmdResult<bool> {
    with_session(&state, |s| s.key(&event))?
}

#[tauri::command]
fn session_paste(state: State<'_, AppState>, text: String) -> CmdResult<()> {
    with_session(&state, |s| s.paste(&text))?
}

#[tauri::command]
fn session_mouse(state: State<'_, AppState>, report: MouseReport) -> CmdResult<bool> {
    with_session(&state, |s| s.mouse(&report))?
}

#[tauri::command]
fn session_wheel(
    state: State<'_, AppState>,
    lines: i32,
    col: u16,
    row: u16,
    shift: bool,
    alt: bool,
    ctrl: bool,
) -> CmdResult<()> {
    with_session(&state, |s| s.wheel(lines, col, row, shift, alt, ctrl))?
}

#[tauri::command]
fn session_focus(state: State<'_, AppState>, focused: bool) -> CmdResult<()> {
    with_session(&state, |s| s.focus(focused))?
}

#[tauri::command]
fn session_resize(state: State<'_, AppState>, cols: u16, rows: u16, cell_width: u16, cell_height: u16) -> CmdResult<()> {
    with_session(&state, |s| s.resize(cols, rows, cell_width, cell_height))?
}

#[tauri::command]
fn session_scroll(state: State<'_, AppState>, lines: i32) -> CmdResult<()> {
    with_session(&state, |s| s.scroll(lines))
}

/// The page has drawn the last frame it was sent.
#[tauri::command]
fn session_frame_shown(state: State<'_, AppState>) -> CmdResult<()> {
    boot::mark("first_frame_shown");
    with_session(&state, |s| s.frame_shown())
}

#[tauri::command]
fn list_plugins(state: State<'_, AppState>) -> Vec<Plugin> {
    let disabled = state.config.lock().unwrap().plugins.disabled.clone();
    state.adapters.store.plugins(&disabled)
}

/// Profiling counters for the profiler overlay, with this process's memory.
/// Async, so reading the memory off `/proc` happens off the main thread.
#[tauri::command]
async fn session_stats(state: State<'_, AppState>) -> CmdResult<Stats> {
    let mut stats = with_session(&state, |s| s.stats())?;
    stats.memory_bytes = state.adapters.processes.memory(std::process::id());
    Ok(stats)
}

/// A boot stage the page reached; see [`boot`].
#[tauri::command]
fn boot_mark(stage: String) {
    let known = ["script_started", "settings_applied", "fonts_ready", "session_started", "first_paint"];
    if let Some(stage) = known.into_iter().find(|k| *k == stage) {
        boot::mark(stage);
    }
}

/// Close gracefully: the page animates while the session hangs up, and the app
/// exits once both are done. A program slow to let go cannot hold the window
/// open past [`CLOSE_TIMEOUT`].
fn close(app: &AppHandle) {
    if app.state::<AppState>().closing.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = app.emit("window-closing", ());
    let app = app.clone();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let (done, torn_down) = std::sync::mpsc::channel();
        let handle = app.clone();
        std::thread::spawn(move || {
            let session = handle.state::<AppState>().session.lock().unwrap().take();
            drop(session);
            let _ = done.send(());
        });
        std::thread::sleep(CLOSE_ANIMATION);
        let _ = torn_down.recv_timeout(CLOSE_TIMEOUT.saturating_sub(started.elapsed()));
        log::info!("closed in {:?}", started.elapsed());
        app.exit(0);
    });
}

/// The page has painted its first frame: show the window. The window is
/// created hidden so it never appears as an empty (transparent) frame.
#[tauri::command]
fn window_ready(app: AppHandle) {
    boot::mark("window_ready");
    show_window(&app);
}

fn show_window(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.shown.swap(true, Ordering::SeqCst) {
        return;
    }
    log::info!("showing the window {:?} after start", state.started.elapsed());
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    redraw_after_remap(app);
}

/// Ask the page to repaint everything once the window has been (re)mapped.
///
/// On Linux, and Wayland in particular, WebKitGTK may throw away what it drew
/// while the window was unmapped (the window starts hidden, and changing the
/// decorations re-creates the surface). The window is transparent, so until
/// something on the page changes, the compositor is handed an empty buffer
/// and the window is mapped but invisible. A full repaint gives WebKit fresh
/// damage to commit. It is sent twice: right away, and after the compositor
/// has had a moment to configure the surface, which on Wayland can arrive
/// after the first repaint was already committed to the old one.
pub(crate) fn redraw_after_remap(app: &AppHandle) {
    let _ = app.emit("window-shown", ());
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(REMAP_SETTLE);
        let _ = handle.emit("window-shown", ());
    });
}

#[tauri::command]
fn session_scroll_to_bottom(state: State<'_, AppState>) -> CmdResult<()> {
    with_session(&state, |s| s.scroll_to_bottom())
}

/// Entry point: handle the command line, then run the app.
pub fn main() {
    boot::start();
    let code = match cli::parse(std::env::args().skip(1)) {
        Ok(cli::Command::Run(launch)) => {
            run(launch, environment::Environment::read());
            0
        },
        Ok(cli::Command::Update { check }) => updates::cli(check, environment::Environment::read()),
        Ok(cli::Command::Version) => {
            println!("tersh {}", env!("CARGO_PKG_VERSION"));
            0
        },
        Ok(cli::Command::Help) => {
            print!("{}", cli::USAGE);
            0
        },
        Err(e) => {
            eprintln!("tersh: {e}\n\n{}", cli::USAGE);
            2
        },
    };
    std::process::exit(code);
}

pub fn run(launch: cli::Launch, env: environment::Environment) {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let adapters = compose::Adapters::native(&env);
    if let Err(e) = adapters.store.ensure() {
        log::warn!("{e}");
    }
    let config = adapters.store.load();
    for warning in &config.warnings {
        log::warn!("config: {warning}");
    }

    boot::mark("config_loaded");

    let sink: Arc<ChannelSink> = Arc::default();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .register_uri_scheme_protocol(cards::SCHEME, cards::protocol)
        .manage(cards::CardStore::new(config.rich.html_network))
        .manage(AppState {
            adapters,
            config: Mutex::new(config.clone()),
            sink: sink.clone(),
            session: Mutex::new(None),
            launch: Mutex::new(launch.clone()),
            env,
            shown: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            started: std::time::Instant::now(),
        })
        .invoke_handler(tauri::generate_handler![
            settings::get_settings,
            settings::reload_config,
            settings::open_config,
            session_start,
            session_write,
            session_key,
            session_paste,
            session_mouse,
            session_wheel,
            session_focus,
            session_resize,
            session_scroll,
            session_scroll_to_bottom,
            session_frame_shown,
            session_stats,
            window_ready,
            boot_mark,
            cards::card_html_put,
            cards::card_html_drop,
            list_plugins,
            updates::restart_app,
        ])
        .setup(move |app| {
            boot::mark("app_setup");
            let _ = sink.app.set(app.handle().clone());
            create_window(app.handle(), &config, launch.size)?;
            boot::mark("window_created");
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(SHOW_TIMEOUT);
                if !handle.state::<AppState>().shown.load(Ordering::SeqCst) {
                    log::warn!("the page did not paint within {SHOW_TIMEOUT:?}; showing the window anyway");
                    show_window(&handle);
                }
            });
            settings::watch(app.handle().clone());
            updates::watch(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tersh");

    app.run(|app, event| {
        if let RunEvent::WindowEvent { event: WindowEvent::CloseRequested { api, .. }, .. } = &event {
            // A second request while closing goes through at once.
            if !app.state::<AppState>().closing.load(Ordering::SeqCst) {
                api.prevent_close();
                close(app);
            }
        }
        if let RunEvent::Exit = event {
            // The process exits right after this without dropping managed
            // state, so end the session here: the program gets its hangup and
            // the rich socket file is removed.
            let session = app.state::<AppState>().session.lock().unwrap().take();
            drop(session);
        }
    });
}

fn create_window(app: &AppHandle, config: &Config, size: Option<(f64, f64)>) -> tauri::Result<()> {
    let (width, height) = size.unwrap_or((config.window.width, config.window.height));
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("tersh")
        .inner_size(width, height)
        .min_inner_size(200.0, 100.0)
        .visible(false)
        .decorations(config.window.decorations)
        .transparent(true)
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .shadow(true)
        .on_page_load(|_, payload| match payload.event() {
            tauri::webview::PageLoadEvent::Started => boot::mark("page_load_started"),
            tauri::webview::PageLoadEvent::Finished => boot::mark("page_load_finished"),
        })
        .build()?;

    if config.window.blur {
        apply_blur(&window);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_blur(window: &tauri::WebviewWindow) {
    use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial};
    if let Err(e) = apply_vibrancy(window, NSVisualEffectMaterial::HudWindow, None, None) {
        log::warn!("vibrancy unavailable: {e}");
    }
}

#[cfg(target_os = "windows")]
fn apply_blur(window: &tauri::WebviewWindow) {
    use window_vibrancy::{apply_acrylic, apply_blur};
    if apply_acrylic(window, Some((18, 18, 18, 125))).is_err() {
        if let Err(e) = apply_blur(window, Some((18, 18, 18, 125))) {
            log::warn!("blur unavailable: {e}");
        }
    }
}

/// On Linux the backdrop blur is up to the compositor (e.g. KDE's blur effect or
/// Hyprland's `decoration:blur`); the window itself is transparent.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn apply_blur(_window: &tauri::WebviewWindow) {}

// Not on macOS, where a second `generate_context!` in one binary won't link.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    #[test]
    fn the_page_is_embedded() {
        // A dev build serves the page from the dev server instead.
        if tauri::is_dev() {
            return;
        }
        let context: tauri::Context = tauri::generate_context!();
        assert!(context.assets().get(&"index.html".into()).is_some());
    }
}
