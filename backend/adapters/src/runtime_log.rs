//! Dedicated runtime profile log adapter.
//!
//! Writes runtime performance stats to a dedicated log file, ensuring the file size
//! stays bounded at ~50MB by rotating to `<file>.1` when the ceiling is reached.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use tersh_app::ports::RuntimeLogWriter;
use tersh_domain::error::{AppError, Code, Result};

/// Default maximum size for the dedicated runtime log file: 50MB.
pub const DEFAULT_MAX_LOG_BYTES: u64 = 50 * 1024 * 1024;

/// A bounded rotating file logger that limits the log size to `max_bytes` (~50MB).
#[derive(Debug)]
pub struct RotatingFileLog {
    path: PathBuf,
    max_bytes: u64,
    file: Mutex<Option<File>>,
    current_size: AtomicU64,
}

impl RotatingFileLog {
    /// Create a logger targeting `path` with a fixed size limit of `max_bytes`.
    pub fn new(path: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            path: path.into(),
            max_bytes,
            file: Mutex::new(None),
            current_size: AtomicU64::new(0),
        }
    }

    /// The default runtime log location (`~/.local/state/tersh/runtime.log`).
    pub fn default_path() -> PathBuf {
        let base = dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("tersh").join("runtime.log")
    }

    /// Create a logger at the platform's default location with the 50MB limit.
    pub fn at_default_path() -> Self {
        Self::new(Self::default_path(), DEFAULT_MAX_LOG_BYTES)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn open_or_rotate<'a>(&self, file_lock: &'a mut Option<File>, append_len: u64) -> Result<&'a mut File> {
        let open_file = |path: &Path| -> Result<File> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| AppError::new(Code::ConfigRead, "could not create log directory").because(e))?;
            }
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| AppError::new(Code::ConfigRead, "could not open runtime log file").because(e))
        };

        if file_lock.is_none() {
            let file = open_file(&self.path)?;
            let size = file.metadata().map(|m| m.len()).unwrap_or(0);
            self.current_size.store(size, Ordering::SeqCst);
            *file_lock = Some(file);
        }

        let curr = self.current_size.load(Ordering::SeqCst);
        if curr + append_len > self.max_bytes {
            // Drop current file handle to allow renaming
            file_lock.take();

            let rotated = self.path.with_file_name(format!(
                "{}.1",
                self.path.file_name().unwrap_or_default().to_string_lossy()
            ));
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&self.path, &rotated);

            let new_file = open_file(&self.path)?;
            self.current_size.store(0, Ordering::SeqCst);
            *file_lock = Some(new_file);
        }

        Ok(file_lock.as_mut().unwrap())
    }
}

impl RuntimeLogWriter for RotatingFileLog {
    fn write_entry(&self, entry: &str) -> Result<()> {
        let mut lock = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let line = format!("[{now}] {entry}\n");
        let bytes = line.as_bytes();

        let file = self.open_or_rotate(&mut lock, bytes.len() as u64)?;
        file.write_all(bytes)
            .map_err(|e| AppError::new(Code::ConfigRead, "could not write to runtime log").because(e))?;
        file.flush()
            .map_err(|e| AppError::new(Code::ConfigRead, "could not flush runtime log").because(e))?;
        self.current_size.fetch_add(bytes.len() as u64, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotating_file_log_bounds_size_with_rotation() {
        let dir = std::env::temp_dir().join("tersh_test_log");
        let _ = fs::remove_dir_all(&dir);
        let log_path = dir.join("test_runtime.log");
        let rotated_path = dir.join("test_runtime.log.1");

        // Set max size small (100 bytes) to test rotation
        let logger = RotatingFileLog::new(&log_path, 100);

        // Write entries
        logger.write_entry("first line").unwrap();
        assert!(log_path.exists());

        // Fill past 100 bytes
        for i in 0..10 {
            logger.write_entry(&format!("filling log entry number {i}")).unwrap();
        }

        // Rotated file must exist and current log file must exist and be <= 100 bytes
        assert!(rotated_path.exists(), "rotated log file exists");
        let current_len = fs::metadata(&log_path).unwrap().len();
        assert!(current_len <= 100, "current file stays bounded: {current_len}");

        let _ = fs::remove_dir_all(&dir);
    }
}
