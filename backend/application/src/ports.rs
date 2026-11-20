//! Ports: what the application needs from the outside world (driven ports,
//! implemented in `tersh-adapters`) and what it offers to it (the [`Sink`] a
//! UI implements to receive output).

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use tersh_domain::config::Cursor;
use tersh_domain::rich::AnchorContext;
use tersh_domain::error::Result;
use tersh_domain::{Config, Frame, Rgb, TermEvent, WindowSize};

// ---- output to the UI -----------------------------------------------------------

/// Receives everything a session produces. Implemented by UI adapters.
pub trait Sink: Send + Sync + 'static {
    fn frame(&self, frame: Frame);
    /// A rich-media message with its anchor resolved (see `tersh_domain::rich::resolve_anchor`).
    fn rich(&self, message: Value);
    fn event(&self, event: TermEvent);
    /// Whether the UI calls [`Session::frame_shown`](crate::Session::frame_shown)
    /// once it has drawn a frame. If so, the session keeps at most one frame in
    /// flight, so a UI that paints slower than output arrives isn't sent frames
    /// it would only throw away.
    fn acks_frames(&self) -> bool {
        false
    }
}

// ---- time -------------------------------------------------------------------------

/// The use cases' only source of time, so tests can control it. Monotonic:
/// used for frame pacing and for measuring how long things take.
pub trait TimePort: Send + Sync {
    fn now(&self) -> Instant;
    fn sleep(&self, duration: Duration);
}

// ---- pseudo-terminals ------------------------------------------------------------

/// What to run in a new pseudo-terminal.
#[derive(Debug, Clone, Default)]
pub struct SpawnRequest {
    /// `None` means the system's default shell.
    pub shell: Option<String>,
    pub args: Vec<String>,
    /// `None` means the user's home directory.
    pub cwd: Option<PathBuf>,
    /// Inherited variables to remove before `env` is applied.
    pub env_remove: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// A process running in a pseudo-terminal.
pub struct PtyProcess {
    /// What the program writes to the terminal.
    pub output: Box<dyn Read + Send>,
    /// What the user types.
    pub input: Box<dyn Write + Send>,
    pub control: Box<dyn PtyControl>,
    pub child: Box<dyn ChildProcess>,
    /// The program that was started, for messages.
    pub program: String,
}

pub trait PtyControl: Send {
    fn resize(&self, size: WindowSize) -> Result<()>;
    /// Leader of the terminal's foreground process group (the shell when it is at its prompt).
    fn foreground_pid(&self) -> Option<u32>;
    /// Stop using the terminal: a blocked or later read of the process's
    /// `output` returns end-of-file, and writes to its `input` fail. Called
    /// when the session ends, because a background program can keep the
    /// terminal open after the shell has gone.
    fn hangup(&self);
    /// Optional access to Unix TTY control when running on a POSIX system.
    fn as_unix_tty(&self) -> Option<&dyn UnixTtyControl> {
        None
    }
    /// Optional mutable access to Unix TTY control when running on a POSIX system.
    fn as_unix_tty_mut(&mut self) -> Option<&mut (dyn UnixTtyControl + Send)> {
        None
    }
}

pub trait ChildProcess: Send {
    /// Block until the process exits; returns its exit code if it has one.
    fn wait(&mut self) -> Option<u32>;
    fn killer(&self) -> Box<dyn ProcessKiller>;
    fn pid(&self) -> Option<u32>;
}

pub trait ProcessKiller: Send + Sync {
    fn kill(&mut self);
}

/// Starts programs in pseudo-terminals.
pub trait PtySystem: Send + Sync {
    fn spawn(&self, request: &SpawnRequest) -> Result<PtyProcess>;
}

/// Information about running processes.
pub trait ProcessInspector: Send + Sync {
    /// Program name, e.g. `nvim`.
    fn name(&self, pid: u32) -> Option<String>;
    /// Current working directory.
    fn cwd(&self, pid: u32) -> Option<PathBuf>;
    /// Resident memory in bytes, where the platform reports it.
    fn memory(&self, _pid: u32) -> Option<u64> {
        None
    }
}

// ---- terminal emulation ------------------------------------------------------------

/// Settings an emulator can change while running.
#[derive(Debug, Clone)]
pub struct EmulatorOptions {
    pub cols: u16,
    pub rows: u16,
    pub scrollback: usize,
    pub cursor: Cursor,
}

/// What an emulator asks of its host while interpreting output.
pub trait TermHost: Send + Sync {
    /// Send bytes back to the program (answers to device queries).
    fn reply(&self, text: &str);
    fn event(&self, event: TermEvent);
    /// A palette colour, for colour queries (0-255, 256 fg, 257 bg, 258 cursor).
    fn color(&self, index: usize) -> Rgb;
    fn window_size(&self) -> WindowSize;
    /// A measurement of the emulator itself, from the [`crate::instrumented`]
    /// decorator. Hosts that don't profile ignore it.
    fn measured(&self, _measurement: Measurement) {}
}

/// How long an emulator call took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measurement {
    /// Parsing program output ([`Emulator::advance`]).
    Advance(Duration),
    /// Building a frame ([`Emulator::frame`]).
    Frame(Duration),
}

/// Scrolling the viewport through history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Positive is up, into history.
    Lines(i32),
    Bottom,
}

/// A VT emulator: interprets program output and keeps the screen state.
pub trait Emulator: Send {
    /// Interpret program output.
    fn advance(&mut self, bytes: &[u8]);
    /// When a synchronized update (DEC mode 2026) is buffering output, its deadline.
    fn sync_deadline(&self) -> Option<Instant>;
    /// Apply output held by a synchronized update now.
    fn flush_sync(&mut self);
    fn resize(&mut self, cols: u16, rows: u16);
    fn scroll(&mut self, scroll: Scroll);
    /// Cursor position and screen, for anchoring rich cards.
    fn anchor_context(&self) -> AnchorContext;
    fn alt_screen(&self) -> bool;
    /// Current terminal mode bitmask (`TermMode` flags).
    fn mode(&self) -> u32 {
        0
    }
    /// The viewport rows changed since the last call (all of them if `full`).
    fn frame(&mut self, full: bool) -> Frame;
    fn set_options(&mut self, options: &EmulatorOptions);
    /// Optional access to the in-band VT stream protocol interface.
    fn as_vt_stream(&mut self) -> Option<&mut dyn VtStreamProtocol> {
        None
    }
}

pub trait EmulatorFactory: Send + Sync {
    fn create(&self, options: &EmulatorOptions, host: Arc<dyn TermHost>) -> Box<dyn Emulator>;
}

impl<F: EmulatorFactory + ?Sized> EmulatorFactory for &F {
    fn create(&self, options: &EmulatorOptions, host: Arc<dyn TermHost>) -> Box<dyn Emulator> {
        (**self).create(options, host)
    }
}

// ---- user settings ------------------------------------------------------------------

/// A user plugin's source.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Plugin {
    pub name: String,
    pub source: String,
    pub style: Option<String>,
}

/// Modification times of a set of files, compared between polls to detect changes.
pub type Fingerprint = Vec<(PathBuf, Option<SystemTime>)>;

/// Something whose files can change while tersh runs.
pub trait Watchable: Send + Sync {
    fn fingerprint(&self) -> Fingerprint;
}

/// Where the user's settings live (normally `~/.config/tersh`).
pub trait ConfigStore: Send + Sync {
    /// Load and parse the config; problems become warnings.
    fn load(&self) -> Config;
    /// Create the config file from the commented template if it doesn't exist.
    fn ensure(&self) -> Result<()>;
    /// The user stylesheet, if any.
    fn style(&self) -> Option<String>;
    /// Every theme name that can be used.
    fn themes(&self) -> Vec<String>;
    fn plugins(&self, disabled: &[String]) -> Vec<Plugin>;
    fn config_path(&self) -> PathBuf;
    /// Config, theme and stylesheet files.
    fn settings_files(&self) -> Fingerprint;
    /// Plugin sources and styles.
    fn plugin_files(&self) -> Fingerprint;
}

// ---- sessions --------------------------------------------------------------------------

/// Starts sessions: picks the PTY, emulator, clock and (optionally) the rich
/// socket a [`crate::Session`] runs on. Driving adapters (the desktop window, a
/// test harness) hold one of these instead of naming concrete adapters, so the
/// whole terminal stack can be swapped at the composition root.
pub trait SessionLauncher: Send + Sync {
    /// Start a session sending its output to `sink`. `rich` asks for the
    /// rich-message socket where the platform has one.
    fn launch(&self, options: crate::SessionOptions, rich: bool, sink: Arc<dyn Sink>) -> Result<crate::Session>;
}

// ---- updates ----------------------------------------------------------------------------

/// Where releases are published.
pub trait ReleaseSource {
    /// The latest release's tag, e.g. `v0.2.0`.
    fn latest(&self) -> Result<String>;
}

/// Installs a release over the current installation.
pub trait Installer {
    fn install(&self, tag: &str) -> Result<()>;
}

// ---- runtime logging --------------------------------------------------------------------

/// Sink for writing runtime profile log entries.
pub trait RuntimeLogWriter: Send + Sync + std::fmt::Debug {
    /// Write a formatted runtime profile entry to the log destination.
    fn write_entry(&self, entry: &str) -> Result<()>;
}

// ---- unix terminal protocol -------------------------------------------------------

/// POSIX standard terminal signals sent out-of-band or generated by line discipline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TerminalSignal {
    /// SIGINT (Interrupt, generated by `VINTR` / Ctrl+C).
    Interrupt,
    /// SIGQUIT (Quit, generated by `VQUIT` / Ctrl+\).
    Quit,
    /// SIGTSTP (Terminal Stop, generated by `VSUSP` / Ctrl+Z).
    Suspend,
    /// SIGWINCH (Window size changed via `TIOCSWINSZ`).
    WindowChange,
    /// SIGHUP (Hangup, controlling terminal closed).
    Hangup,
}

/// Snapshot of POSIX termios line discipline state (flags and control characters).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TermiosSnapshot {
    /// Input modes (e.g. `ICRNL`, `IXON`, `IUTF8`).
    pub iflag: u32,
    /// Output modes (e.g. `OPOST`, `ONLCR`).
    pub oflag: u32,
    /// Control modes (e.g. `CS8`, `CREAD`).
    pub cflag: u32,
    /// Local modes (e.g. `ISIG`, `ICANON`, `ECHO`, `ECHOE`).
    pub lflag: u32,
    /// Control characters (indexed by `VINTR`, `VQUIT`, `VERASE`, `VKILL`, `VEOF`, `VTIME`, `VMIN`, `VSUSP`, etc.).
    pub c_cc: [u8; 32],
}

impl TermiosSnapshot {
    pub const ICANON: u32 = 0x0002;
    pub const ECHO: u32 = 0x0008;
    pub const ISIG: u32 = 0x0001;
    pub const IEXTEN: u32 = 0x8000;

    /// Whether canonical line-buffered mode is enabled (false = raw / non-canonical).
    pub fn is_canonical(&self) -> bool {
        (self.lflag & Self::ICANON) != 0
    }

    /// Whether echoing of input characters is enabled.
    pub fn is_echo(&self) -> bool {
        (self.lflag & Self::ECHO) != 0
    }

    /// Whether signals (`SIGINT`, `SIGQUIT`, `SIGTSTP`) are generated by special characters.
    pub fn is_signals_enabled(&self) -> bool {
        (self.lflag & Self::ISIG) != 0
    }
}

/// Out-of-band Unix TTY line discipline and device control port.
pub trait UnixTtyControl: Send {
    /// Current terminal window geometry.
    fn window_size(&self) -> Result<WindowSize>;
    /// Request a terminal window resize (`TIOCSWINSZ` / `SIGWINCH`).
    fn resize(&self, size: WindowSize) -> Result<()>;
    /// Leader of the foreground process group (`TIOCGPGRP`).
    fn foreground_pgrp(&self) -> Option<u32>;
    /// Send an out-of-band signal to the terminal's foreground process group.
    fn signal(&self, sig: TerminalSignal) -> Result<()>;
    /// Snapshot the current termios line discipline configuration.
    fn termios(&self) -> Result<TermiosSnapshot>;
    /// Hang up the controlling terminal (`SIGHUP`).
    fn hangup(&self);
}

/// Standard ANSI / ECMA-48 escape sequence categories.
#[derive(Debug, Clone, PartialEq)]
pub enum VtCommand {
    /// Printable text characters.
    Print(String),
    /// Single C0 or C1 control character (e.g. `\n`, `\r`, `\t`, `\x07`, `\x08`).
    Execute(u8),
    /// Control Sequence Introducer (`ESC [`), e.g. cursor moves, erasing, SGR styling.
    Csi {
        params: Vec<i64>,
        intermediates: Vec<u8>,
        action: char,
    },
    /// Operating System Command (`ESC ]`), e.g. title, palette, clipboard, rich cards.
    Osc {
        command: u32,
        payload: Vec<u8>,
    },
    /// Device Control String (`ESC P`), e.g. tmux passthrough or graphics.
    Dcs {
        params: Vec<i64>,
        intermediates: Vec<u8>,
        action: char,
        data: Vec<u8>,
    },
    /// Two-character escape sequences (`ESC <char>`), e.g. keypad modes, cursor save/restore.
    Esc(char),
}

/// In-band terminal modes negotiated between the host and running programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TerminalMode {
    AlternateScreen,
    BracketedPaste,
    MouseNormal,
    MouseButtonTracking,
    MouseAnyTracking,
    MouseSgr,
    FocusReporting,
    KittyKeyboardProtocol,
    SynchronizedUpdate,
    ApplicationCursorKeys,
    ApplicationKeypad,
}

/// Queries programs send to the terminal device over the byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceQuery {
    CursorPosition,
    PrimaryAttributes,
    SecondaryAttributes,
    Color { index: usize },
}

/// Replies the terminal returns to the program over the byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceReply {
    CursorPosition { row: u16, col: u16 },
    Attributes(String),
    Color { index: usize, color: Rgb },
}

/// In-band VT stream protocol parser and dispatch port.
pub trait VtStreamProtocol: Send {
    /// Feed raw bytes from the program/PTY into the VT stream protocol parser.
    fn advance(&mut self, bytes: &[u8]);
    /// Whether a specific in-band terminal mode is currently active.
    fn is_mode_active(&self, mode: TerminalMode) -> bool;
    /// Query a device state property.
    fn query(&self, query: DeviceQuery) -> Option<DeviceReply>;
    /// Current grid dimensions (cols, rows).
    fn grid_size(&self) -> (u16, u16);
}

/// The unified Unix terminal protocol port: combines POSIX out-of-band TTY line discipline
/// and in-band VT/ECMA-48 stream protocol processing into a cohesive Unix terminal contract.
pub trait UnixTerminalProtocol: Send {
    /// Out-of-band TTY line discipline and device control interface.
    fn tty(&self) -> &dyn UnixTtyControl;
    /// In-band VT stream protocol processor.
    fn stream(&mut self) -> &mut dyn VtStreamProtocol;
}

/// A combined Unix terminal driver pairing a TTY control handle and a VT stream protocol engine.
pub struct UnixTerminalDriver<'a> {
    pub tty: &'a mut (dyn UnixTtyControl + Send),
    pub stream: &'a mut dyn VtStreamProtocol,
}

impl<'a> UnixTerminalDriver<'a> {
    pub fn new(tty: &'a mut (dyn UnixTtyControl + Send), stream: &'a mut dyn VtStreamProtocol) -> Self {
        Self { tty, stream }
    }
}

impl<'a> UnixTerminalProtocol for UnixTerminalDriver<'a> {
    fn tty(&self) -> &dyn UnixTtyControl {
        &*self.tty
    }

    fn stream(&mut self) -> &mut dyn VtStreamProtocol {
        self.stream
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeTty {
        size: WindowSize,
        pgrp: Option<u32>,
        termios: TermiosSnapshot,
    }

    impl UnixTtyControl for FakeTty {
        fn window_size(&self) -> Result<WindowSize> {
            Ok(self.size)
        }
        fn resize(&self, size: WindowSize) -> Result<()> {
            assert!(size.cols > 0 && size.rows > 0);
            Ok(())
        }
        fn foreground_pgrp(&self) -> Option<u32> {
            self.pgrp
        }
        fn signal(&self, _sig: TerminalSignal) -> Result<()> {
            Ok(())
        }
        fn termios(&self) -> Result<TermiosSnapshot> {
            Ok(self.termios.clone())
        }
        fn hangup(&self) {}
    }

    struct FakeStream {
        modes: Vec<TerminalMode>,
        cols: u16,
        rows: u16,
    }

    impl VtStreamProtocol for FakeStream {
        fn advance(&mut self, _bytes: &[u8]) {}
        fn is_mode_active(&self, mode: TerminalMode) -> bool {
            self.modes.contains(&mode)
        }
        fn query(&self, query: DeviceQuery) -> Option<DeviceReply> {
            match query {
                DeviceQuery::CursorPosition => Some(DeviceReply::CursorPosition { row: 1, col: 1 }),
                _ => None,
            }
        }
        fn grid_size(&self) -> (u16, u16) {
            (self.cols, self.rows)
        }
    }

    #[test]
    fn termios_snapshot_inspects_line_discipline() {
        let mut t = TermiosSnapshot::default();
        assert!(!t.is_canonical());
        assert!(!t.is_echo());
        assert!(!t.is_signals_enabled());

        t.lflag |= TermiosSnapshot::ICANON | TermiosSnapshot::ECHO | TermiosSnapshot::ISIG;
        assert!(t.is_canonical());
        assert!(t.is_echo());
        assert!(t.is_signals_enabled());
    }

    #[test]
    fn unix_terminal_driver_bridges_tty_and_stream() {
        let mut tty = FakeTty {
            size: WindowSize { cols: 80, rows: 24, cell_width: 8, cell_height: 16 },
            pgrp: Some(42),
            termios: TermiosSnapshot {
                lflag: TermiosSnapshot::ICANON | TermiosSnapshot::ECHO,
                ..Default::default()
            },
        };
        let mut stream = FakeStream {
            modes: vec![TerminalMode::AlternateScreen, TerminalMode::BracketedPaste],
            cols: 80,
            rows: 24,
        };

        let mut driver = UnixTerminalDriver::new(&mut tty, &mut stream);
        assert_eq!(driver.tty().foreground_pgrp(), Some(42));
        assert!(driver.tty().termios().unwrap().is_canonical());
        assert!(driver.stream().is_mode_active(TerminalMode::AlternateScreen));
        assert!(!driver.stream().is_mode_active(TerminalMode::MouseSgr));
        assert_eq!(driver.stream().grid_size(), (80, 24));
    }
}
