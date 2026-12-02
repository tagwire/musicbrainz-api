//! Rate-limit coordination between processes (ADR-014, level 2).
//!
//! One file per host holds the next free slot, in Unix milliseconds
//! (8 bytes, little-endian). Each reservation takes an exclusive lock on the
//! file, reads the slot, writes the following one and releases the lock.
//! Only the slot is shared: the adaptive interval stays per process.
//!
//! This is the only file of the core doing I/O. Any I/O error switches the
//! limiter back to process-only coordination for good, with a single
//! warning: coordination failing is never an error for a request.
//!
//! The file format is a stable interface (ADR-022): two major versions of
//! the crate in one process coordinate through it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A slot further than this in the future is aberrant (clock jump).
const MAX_AHEAD_MS: u64 = 60_000;
/// Longest wait for the lock.
const LOCK_TIMEOUT: Duration = Duration::from_millis(500);

/// Pure slot computation: `(slot, next)` from the value read in the file.
///
/// - no value, or an aberrant one (more than 60 s ahead): the slot is now;
/// - otherwise the later of the stored slot and now.
pub(crate) fn next_slot(read_ms: Option<u64>, now_ms: u64, interval_ms: u64) -> (u64, u64) {
    let slot = match read_ms {
        Some(r) if r <= now_ms.saturating_add(MAX_AHEAD_MS) => r.max(now_ms),
        _ => now_ms,
    };
    (slot, slot.saturating_add(interval_ms))
}

/// The slot file of one host.
#[derive(Debug)]
pub(crate) struct SlotFile {
    path: PathBuf,
    disabled: AtomicBool,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl SlotFile {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            disabled: AtomicBool::new(false),
        }
    }

    /// Reserves the next machine-wide slot; returns the wait, or `None` when
    /// coordination is unavailable (the caller keeps its own slot). A wait
    /// of `max_wait` or more is returned without taking the slot.
    pub(crate) fn reserve(
        &self,
        wall: SystemTime,
        interval: Duration,
        max_wait: Duration,
    ) -> Option<Duration> {
        if self.disabled.load(Ordering::Relaxed) {
            return None;
        }
        match self.try_reserve(wall, interval, max_wait) {
            Ok(wait) => Some(wait),
            Err(e) => {
                if !self.disabled.swap(true, Ordering::Relaxed) {
                    #[cfg(feature = "tracing")]
                    tracing::warn!(
                        target: "musicbrainz_api::throttle",
                        path = %self.path.display(),
                        error = %e,
                        "cross-process coordination unavailable; falling back to this process only"
                    );
                    #[cfg(not(feature = "tracing"))]
                    let _ = e;
                }
                None
            }
        }
    }

    fn try_reserve(
        &self,
        wall: SystemTime,
        interval: Duration,
        max_wait: Duration,
    ) -> std::io::Result<Duration> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.path)?;
        lock_with_timeout(&file)?;
        let result = (|| {
            let mut buf = [0u8; 8];
            file.seek(SeekFrom::Start(0))?;
            // A short or corrupt file counts as "no slot" and is rewritten.
            let read = match file.read_exact(&mut buf) {
                Ok(()) => Some(u64::from_le_bytes(buf)),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => None,
                Err(e) => return Err(e),
            };
            let now_ms = millis(wall.duration_since(UNIX_EPOCH).unwrap_or_default());
            let (slot, next) = next_slot(read, now_ms, millis(interval));
            let wait = Duration::from_millis(slot.saturating_sub(now_ms));
            if wait >= max_wait && !wait.is_zero() {
                // Too late for the caller: the slot stays free.
                return Ok(wait);
            }
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&next.to_le_bytes())?;
            file.set_len(8)?;
            file.flush()?;
            Ok(wait)
        })();
        let unlocked = fs4::FileExt::unlock(&file);
        let wait = result?;
        unlocked?;
        Ok(wait)
    }
}

fn lock_with_timeout(file: &File) -> std::io::Result<()> {
    let start = Instant::now();
    loop {
        // Fully qualified: std's inherent `File::try_lock` needs Rust 1.89.
        match fs4::FileExt::try_lock(file) {
            Ok(()) => return Ok(()),
            Err(fs4::TryLockError::WouldBlock) if start.elapsed() < LOCK_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(fs4::TryLockError::WouldBlock) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "slot file lock timed out",
                ));
            }
            Err(fs4::TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// Default directory of the slot files: `$XDG_RUNTIME_DIR` on Linux, else
/// the user's cache directory.
pub(crate) fn default_dir() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_RUNTIME_DIR")
            .or_else(|| var("XDG_CACHE_HOME"))
            .or_else(|| var("HOME").map(|h| h.join(".cache")))
    }?;
    Some(base.join("musicbrainz-api"))
}

/// File name of a host key: only `[A-Za-z0-9._-]`.
pub(crate) fn file_name(host_key: &str) -> String {
    let safe: String = host_key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || ".-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}.slot")
}

/// Slot file for `host_key` in `dir`.
pub(crate) fn slot_file(dir: &Path, host_key: &str) -> SlotFile {
    SlotFile::new(dir.join(file_name(host_key)))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::arithmetic_side_effects,
        reason = "tests"
    )]
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("mb-slot-{name}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn slot_logic() {
        assert_eq!(next_slot(None, 1_000, 1_100), (1_000, 2_100));
        // Stored slot in the past: now.
        assert_eq!(next_slot(Some(500), 1_000, 1_100), (1_000, 2_100));
        // Stored slot ahead: wait for it.
        assert_eq!(next_slot(Some(3_000), 1_000, 1_100), (3_000, 4_100));
        // Aberrant (clock jump): ignored.
        assert_eq!(
            next_slot(Some(1_000 + 61_000), 1_000, 1_100),
            (1_000, 2_100)
        );
        assert_eq!(
            next_slot(Some(u64::MAX), u64::MAX - 5, 1_100),
            (u64::MAX, u64::MAX)
        );
    }

    #[test]
    fn consecutive_reservations_are_spaced() {
        let dir = temp_dir("spaced");
        let f = slot_file(&dir, "https://musicbrainz.org:443");
        assert!(f.path.ends_with("https___musicbrainz.org_443.slot"));
        let wall = SystemTime::now();
        let interval = Duration::from_millis(1_100);
        let waits: Vec<_> = (0..3)
            .map(|_| f.reserve(wall, interval, Duration::MAX).unwrap())
            .collect();
        assert_eq!(waits, [Duration::ZERO, interval, interval * 2]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A slot too far for the caller is reported but not taken.
    #[test]
    fn a_slot_beyond_max_wait_is_not_taken() {
        let dir = temp_dir("max-wait");
        let f = slot_file(&dir, "h");
        let wall = SystemTime::now();
        let interval = Duration::from_millis(1_100);
        assert_eq!(
            f.reserve(wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );
        for _ in 0..5 {
            assert_eq!(f.reserve(wall, interval, interval), Some(interval));
        }
        assert_eq!(f.reserve(wall, interval, Duration::MAX), Some(interval));
        assert_eq!(f.reserve(wall, interval, Duration::MAX), Some(interval * 2));
        // A free slot is taken even with no time left.
        let later = wall + interval * 10;
        assert_eq!(
            f.reserve(later, interval, Duration::ZERO),
            Some(Duration::ZERO)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_file_and_clock_in_the_future_are_tolerated() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let f = slot_file(&dir, "h");
        std::fs::write(&f.path, b"xyz").unwrap();
        let wall = SystemTime::now();
        assert_eq!(
            f.reserve(wall, Duration::from_secs(1), Duration::MAX),
            Some(Duration::ZERO)
        );
        // A slot one hour ahead (another machine's clock): ignored.
        let ahead = millis(wall.duration_since(UNIX_EPOCH).unwrap()) + 3_600_000;
        std::fs::write(&f.path, ahead.to_le_bytes()).unwrap();
        assert_eq!(
            f.reserve(wall, Duration::from_secs(1), Duration::MAX),
            Some(Duration::ZERO)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The lock is waited for, then given up after `LOCK_TIMEOUT`.
    #[test]
    fn a_held_lock_is_waited_for_then_times_out() {
        let dir = temp_dir("lock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("held.slot");
        let holder = File::create(&path).unwrap();
        fs4::FileExt::lock(&holder).unwrap();
        let other = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        // In a thread, so that a lock that never gives up fails the test
        // instead of hanging it.
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = other.try_clone().unwrap();
        std::thread::spawn(move || {
            let start = Instant::now();
            let result = lock_with_timeout(&handle);
            let _ = tx.send((result, start.elapsed()));
        });
        let (result, waited) = rx
            .recv_timeout(LOCK_TIMEOUT * 4)
            .expect("the lock never gave up");
        let err = result.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(waited >= LOCK_TIMEOUT, "{waited:?}");
        assert!(waited < LOCK_TIMEOUT * 4, "{waited:?}");
        // Released while waiting: acquired.
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            fs4::FileExt::unlock(&holder).unwrap();
        });
        lock_with_timeout(&other).unwrap();
        releaser.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn default_dir_is_under_the_user_directories() {
        let dir = default_dir();
        let has_home = ["HOME", "LOCALAPPDATA", "XDG_RUNTIME_DIR", "XDG_CACHE_HOME"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        if has_home {
            let dir = dir.unwrap();
            assert!(dir.ends_with("musicbrainz-api"), "{}", dir.display());
            assert!(dir.is_absolute(), "{}", dir.display());
        }
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_directory_falls_back_for_good() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("readonly");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let f = slot_file(&dir, "h");
        let wall = SystemTime::now();
        // Root can write anywhere: only check when the directory is really read-only.
        if std::fs::write(dir.join("probe"), b"").is_err() {
            assert_eq!(f.reserve(wall, Duration::from_secs(1), Duration::MAX), None);
            assert!(f.disabled.load(Ordering::Relaxed));
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        // Disabled for good, even once writable again.
        if f.disabled.load(Ordering::Relaxed) {
            assert_eq!(f.reserve(wall, Duration::from_secs(1), Duration::MAX), None);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
