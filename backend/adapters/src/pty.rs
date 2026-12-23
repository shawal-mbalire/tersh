//! PTY adapter: pseudo-terminals from `portable-pty`, and the system defaults
//! for what to run (`$SHELL`, the home directory).

use std::io::{Read, Write};
#[cfg(unix)]
use std::sync::Arc;

use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tersh_app::ports::{
    ChildProcess, ProcessKiller, PtyControl, PtyProcess, PtySystem, SpawnRequest, TerminalSignal,
    TermiosSnapshot, UnixTtyControl,
};
use tersh_domain::error::{AppError, Code, Result};
use tersh_domain::WindowSize;

/// The platform's native pseudo-terminals.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativePty;

/// The user's shell: their login shell from the account database, or `$SHELL`
/// for an account that lists none. PowerShell on Windows, which has no login
/// shell. Unix deliberately has no built-in default.
pub fn user_shell(env: &[(String, String)]) -> Option<String> {
    login_shell().or_else(|| env.iter().find(|(k, v)| k == "SHELL" && !v.is_empty()).map(|(_, v)| v.clone()))
}

/// The shell field of this user's account entry.
#[cfg(unix)]
fn login_shell() -> Option<String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer refers to a live local, and `buffer.len()` is its size.
    let status =
        unsafe { libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() || entry.pw_shell.is_null() {
        return None;
    }
    // SAFETY: on success `pw_shell` is a NUL-terminated string inside `buffer`.
    let shell = unsafe { std::ffi::CStr::from_ptr(entry.pw_shell) }.to_str().ok()?;
    (!shell.is_empty()).then(|| shell.to_string())
}

/// Windows PowerShell ships with every supported Windows, so it is always there.
#[cfg(not(unix))]
fn login_shell() -> Option<String> {
    Some("powershell.exe".to_string())
}

impl PtySystem for NativePty {
    fn spawn(&self, request: &SpawnRequest) -> Result<PtyProcess> {
        let pty = portable_pty::native_pty_system()
            .openpty(PtySize {
                rows: request.rows,
                cols: request.cols,
                pixel_width: request.cols * request.cell_width,
                pixel_height: request.rows * request.cell_height,
            })
            .map_err(|e| AppError::new(Code::PtyOpen, "could not open a pseudo-terminal").because(e))?;

        let program = request
            .shell
            .clone()
            .or_else(login_shell)
            .ok_or_else(|| AppError::new(Code::ShellStart, "no login shell: set `shell` in config.toml"))?;
        let mut cmd = CommandBuilder::new(&program);
        cmd.args(&request.args);
        if let Some(cwd) = request.cwd.clone().or_else(dirs::home_dir) {
            cmd.cwd(cwd);
        }
        for key in &request.env_remove {
            cmd.env_remove(key);
        }
        for (key, value) in &request.env {
            cmd.env(key, value);
        }

        let child = pty
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::new(Code::ShellStart, format!("could not start {program}")).because(e))?;
        drop(pty.slave);
        #[cfg(unix)]
        let (output, input, hangup): (Box<dyn Read + Send>, Box<dyn Write + Send>, _) = {
            let open = |e: std::io::Error| AppError::new(Code::PtyOpen, "could not open the pseudo-terminal").because(e);
            let fd = pty.master.as_raw_fd().ok_or_else(|| open(std::io::Error::other("the pty has no descriptor")))?;
            let terminal = Arc::new(unix::Terminal::new(fd).map_err(open)?);
            (Box::new(unix::Output(terminal.clone())), Box::new(unix::Input(terminal.clone())), terminal)
        };
        // On Windows the output ends when the pseudo console closes, which
        // happens when `Control` is dropped with the session.
        #[cfg(not(unix))]
        let (output, input, hangup) = {
            let open = |e| AppError::new(Code::PtyOpen, "could not open the pseudo-terminal").because(e);
            (pty.master.try_clone_reader().map_err(open)?, pty.master.take_writer().map_err(open)?, ())
        };
        Ok(PtyProcess {
            output,
            input,
            control: Box::new(Control { master: pty.master, hangup }),
            child: Box::new(Process(child)),
            program,
        })
    }
}

struct Control {
    master: Box<dyn MasterPty + Send>,
    #[cfg(unix)]
    hangup: Arc<unix::Terminal>,
    #[cfg(not(unix))]
    hangup: (),
}

impl PtyControl for Control {
    fn resize(&self, size: WindowSize) -> Result<()> {
        self.master.resize(PtySize {
            rows: size.rows,
            cols: size.cols,
            pixel_width: size.cols * size.cell_width,
            pixel_height: size.rows * size.cell_height,
            })
            .map_err(|e| AppError::new(Code::PtyResize, "could not resize the terminal").because(e))
    }

    #[cfg(unix)]
    fn foreground_pid(&self) -> Option<u32> {
        self.master.process_group_leader().and_then(|pid| u32::try_from(pid).ok())
    }

    #[cfg(not(unix))]
    fn foreground_pid(&self) -> Option<u32> {
        None
    }

    #[cfg(unix)]
    fn hangup(&self) {
        self.hangup.hangup();
    }

    #[cfg(not(unix))]
    fn hangup(&self) {
        let () = self.hangup;
    }

    #[cfg(unix)]
    fn as_unix_tty(&self) -> Option<&dyn UnixTtyControl> {
        Some(self)
    }

    #[cfg(unix)]
    fn as_unix_tty_mut(&mut self) -> Option<&mut (dyn UnixTtyControl + Send)> {
        Some(self)
    }
}

#[cfg(unix)]
impl UnixTtyControl for Control {
    fn window_size(&self) -> Result<WindowSize> {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let fd = self.hangup.raw_fd();
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } < 0 {
            return Err(AppError::new(Code::PtyResize, "could not query terminal size").because(std::io::Error::last_os_error()));
        }
        Ok(WindowSize {
            cols: ws.ws_col,
            rows: ws.ws_row,
            cell_width: ws.ws_xpixel.checked_div(ws.ws_col).unwrap_or(0),
            cell_height: ws.ws_ypixel.checked_div(ws.ws_row).unwrap_or(0),
        })
    }

    fn resize(&self, size: WindowSize) -> Result<()> {
        PtyControl::resize(self, size)
    }

    fn foreground_pgrp(&self) -> Option<u32> {
        PtyControl::foreground_pid(self)
    }

    fn signal(&self, sig: TerminalSignal) -> Result<()> {
        let pgrp = self.foreground_pgrp();
        self.hangup
            .signal(pgrp, sig)
            .map_err(|e| AppError::new(Code::PtyOpen, "failed to send signal to terminal").because(e))
    }

    fn termios(&self) -> Result<TermiosSnapshot> {
        self.hangup
            .termios()
            .map_err(|e| AppError::new(Code::PtyOpen, "failed to read termios").because(e))
    }

    fn hangup(&self) {
        PtyControl::hangup(self);
    }
}

struct Process(Box<dyn Child + Send + Sync>);

impl ChildProcess for Process {
    fn wait(&mut self) -> Option<u32> {
        self.0.wait().ok().map(|status| status.exit_code())
    }

    fn killer(&self) -> Box<dyn ProcessKiller> {
        Box::new(Killer(self.0.clone_killer()))
    }

    fn pid(&self) -> Option<u32> {
        self.0.process_id()
    }
}

struct Killer(Box<dyn ChildKiller + Send + Sync>);

impl ProcessKiller for Killer {
    fn kill(&mut self) {
        let _ = self.0.kill();
    }
}

/// Reading and writing the terminal without blocking forever.
///
/// A blocking read of the pty master only ends when the program writes or
/// when every copy of the terminal's other end is closed, and a program left
/// running in the background (`cmd &`, `nohup`) can hold one open long after
/// the shell has gone. So reads and writes wait for the terminal and for a
/// hang-up pipe together, and [`Terminal::hangup`] ends them.
#[cfg(unix)]
mod unix {
    use std::io::{self, PipeReader, PipeWriter, Read, Write};
    use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{TerminalSignal, TermiosSnapshot};

    pub struct Terminal {
        /// Our own non-blocking copy of the master.
        fd: OwnedFd,
        /// Closing the write end makes the read end ready for good.
        stop: PipeReader,
        stop_writer: Mutex<Option<PipeWriter>>,
        stopped: AtomicBool,
    }

    impl Terminal {
        pub fn new(master: RawFd) -> io::Result<Self> {
            // SAFETY: `master` is the open master of a pty we own for the duration of this call.
            let fd = unsafe { BorrowedFd::borrow_raw(master) }.try_clone_to_owned()?;
            // SAFETY: plain fcntl and termios calls on a descriptor we own.
            unsafe {
                let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
                if flags < 0 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut termios: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(fd.as_raw_fd(), &mut termios) == 0 {
                    termios.c_iflag |= libc::IUTF8;
                    let _ = libc::tcsetattr(fd.as_raw_fd(), libc::TCSANOW, &termios);
                }
            }
            let (stop, stop_writer) = io::pipe()?;
            Ok(Self { fd, stop, stop_writer: Mutex::new(Some(stop_writer)), stopped: AtomicBool::new(false) })
        }

        pub fn raw_fd(&self) -> RawFd {
            self.fd.as_raw_fd()
        }

        pub fn termios(&self) -> io::Result<TermiosSnapshot> {
            unsafe {
                let mut t: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(self.fd.as_raw_fd(), &mut t) < 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut cc = [0u8; 32];
                let count = t.c_cc.len().min(cc.len());
                cc[..count].copy_from_slice(&t.c_cc[..count]);
                Ok(TermiosSnapshot {
                    iflag: t.c_iflag as u32,
                    oflag: t.c_oflag as u32,
                    cflag: t.c_cflag as u32,
                    lflag: t.c_lflag as u32,
                    c_cc: cc,
                })
            }
        }

        pub fn signal(&self, pgrp: Option<u32>, sig: TerminalSignal) -> io::Result<()> {
            if let Some(pid) = pgrp {
                let sig_num = match sig {
                    TerminalSignal::Interrupt => libc::SIGINT,
                    TerminalSignal::Quit => libc::SIGQUIT,
                    TerminalSignal::Suspend => libc::SIGTSTP,
                    TerminalSignal::WindowChange => libc::SIGWINCH,
                    TerminalSignal::Hangup => libc::SIGHUP,
                };
                unsafe {
                    if libc::kill(-(pid as libc::pid_t), sig_num) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            Ok(())
        }

        pub fn hangup(&self) {
            self.stopped.store(true, Ordering::SeqCst);
            self.stop_writer.lock().unwrap_or_else(|e| e.into_inner()).take();
        }

        fn stopped(&self) -> bool {
            self.stopped.load(Ordering::SeqCst)
        }

        /// Wait until the terminal can be read (or written); false once hung up.
        fn wait(&self, write: bool) -> io::Result<bool> {
            loop {
                match ready(self.fd.as_raw_fd(), write, self.stop.as_raw_fd()) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                    Ok(stop) => return Ok(!stop && !self.stopped()),
                }
            }
        }
    }

    /// Block until `fd` is ready or `stop` is; returns whether `stop` is.
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    fn ready(fd: RawFd, write: bool, stop: RawFd) -> io::Result<bool> {
        let events = if write { libc::POLLOUT } else { libc::POLLIN };
        let mut fds = [
            libc::pollfd { fd, events, revents: 0 },
            libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: `fds` is a valid array of two pollfds.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fds[1].revents != 0)
    }

    /// macOS can't poll() terminals; select() works on them.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn ready(fd: RawFd, write: bool, stop: RawFd) -> io::Result<bool> {
        if fd.max(stop) >= libc::FD_SETSIZE as RawFd {
            return Err(io::Error::other("descriptor too large for select()"));
        }
        // SAFETY: both descriptors are below FD_SETSIZE and the sets are initialised by FD_ZERO.
        unsafe {
            let mut reads: libc::fd_set = std::mem::zeroed();
            let mut writes: libc::fd_set = std::mem::zeroed();
            libc::FD_ZERO(&mut reads);
            libc::FD_ZERO(&mut writes);
            libc::FD_SET(stop, &mut reads);
            libc::FD_SET(fd, if write { &mut writes } else { &mut reads });
            let r = libc::select(fd.max(stop) + 1, &mut reads, &mut writes, std::ptr::null_mut(), std::ptr::null_mut());
            if r < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(libc::FD_ISSET(stop, &reads))
        }
    }

    /// What the program writes; ends (reads 0) on hang-up.
    pub struct Output(pub Arc<Terminal>);

    impl Read for Output {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            loop {
                if self.0.stopped() {
                    return Ok(0);
                }
                // SAFETY: `buf` is valid for `buf.len()` bytes.
                let n = unsafe { libc::read(self.0.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    return Ok(n as usize);
                }
                if n == 0 {
                    // On macOS a non-blocking PTY master can return 0 when no
                    // data is currently readable; wait for readiness before
                    // treating 0 as end-of-file.
                    if !self.0.wait(false)? {
                        return Ok(0);
                    }
                    let n = unsafe { libc::read(self.0.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                    if n >= 0 {
                        return Ok(n as usize);
                    }
                }
                let err = io::Error::last_os_error();
                match err.kind() {
                    io::ErrorKind::Interrupted => {},
                    io::ErrorKind::WouldBlock => {
                        if !self.0.wait(false)? {
                            return Ok(0);
                        }
                    },
                    // EIO: every copy of the other end has closed.
                    _ => return Err(err),
                }
            }
        }
    }

    /// What the user types; fails with `BrokenPipe` after hang-up.
    pub struct Input(pub Arc<Terminal>);

    impl Write for Input {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            loop {
                if self.0.stopped() {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                // SAFETY: `buf` is valid for `buf.len()` bytes.
                let n = unsafe { libc::write(self.0.fd.as_raw_fd(), buf.as_ptr().cast(), buf.len()) };
                if n >= 0 {
                    return Ok(n as usize);
                }
                let err = io::Error::last_os_error();
                match err.kind() {
                    io::ErrorKind::Interrupted => {},
                    io::ErrorKind::WouldBlock => {
                        if !self.0.wait(true)? {
                            return Err(io::ErrorKind::BrokenPipe.into());
                        }
                    },
                    _ => return Err(err),
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn starts_powershell_when_nothing_names_a_shell() {
        assert_eq!(user_shell(&[]).as_deref(), Some("powershell.exe"));
        let request = SpawnRequest {
            shell: None,
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            env_remove: Vec::new(),
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        };
        let mut process = NativePty.spawn(&request).expect("PowerShell starts");
        assert_eq!(process.program, "powershell.exe");
        process.child.killer().kill().ok();
    }
}
