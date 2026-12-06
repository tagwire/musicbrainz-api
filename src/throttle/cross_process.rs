//! Rate-limit coordination between processes.
//!
//! One file per host holds the next free slot, in Unix milliseconds
//! (8 bytes, little-endian). Each reservation takes an exclusive lock on the
//! file, reads the slot, writes the following one and releases the lock.
//! Only the slot is shared: the adaptive interval stays per process.
//!
//! This is the only file of the core doing I/O. It never blocks on the
//! lock: when another process holds it, the caller is told to try again a
//! few milliseconds later, and waits as it waits for a slot (an async
//! client yields to its runtime). After an I/O error, or a lock held for
//! longer than `LOCK_TIMEOUT`, the limiter falls back to process-only
//! coordination and tries the file again `RETRY_AFTER` later: coordination
//! failing is never an error for a request.
//!
//! The file format is a stable interface: two major versions of
//! the crate in one process coordinate through it.

use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A slot further than this in the future is aberrant (clock jump). Above
/// the longest spacing the limiter uses (5 min between saturation probes),
/// so that a slot written during a saturation still holds the other
/// processes back.
const MAX_AHEAD_MS: u64 = 600_000;
/// Longest the lock may stay held by others before coordination is
/// suspended.
const LOCK_TIMEOUT: Duration = Duration::from_millis(500);
/// Pause before trying a held lock again.
pub(crate) const LOCK_RETRY: Duration = Duration::from_millis(5);
/// Two busy answers further apart than this belong to different episodes
/// of contention.
const BUSY_GAP: Duration = Duration::from_millis(100);
/// How long coordination stays suspended after a failure.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// The wall clock fell behind the monotonic clock by more than this since
/// the previous reservation: it was set back.
const STEP_BACK: Duration = Duration::from_secs(1);

/// Pure slot computation: `(slot, next)` from the value read in the file.
///
/// - no value, or an aberrant one (more than `max_ahead_ms` ahead): the slot
///   is now;
/// - otherwise the later of the stored slot and now.
pub(crate) fn next_slot(
    read_ms: Option<u64>,
    now_ms: u64,
    interval_ms: u64,
    max_ahead_ms: u64,
) -> (u64, u64) {
    let slot = match read_ms {
        Some(r) if r <= now_ms.saturating_add(max_ahead_ms) => r.max(now_ms),
        _ => now_ms,
    };
    (slot, slot.saturating_add(interval_ms))
}

/// Whether the wall clock was set back between two readings of both
/// clocks: it advanced less than the monotonic clock, by more than
/// [`STEP_BACK`].
fn set_back(before: (Instant, SystemTime), now: Instant, wall: SystemTime) -> bool {
    let mono = now.saturating_duration_since(before.0);
    let behind = match wall.duration_since(before.1) {
        Ok(forward) => mono.saturating_sub(forward),
        Err(back) => mono.saturating_add(back.duration()),
    };
    behind > STEP_BACK
}

/// Answer of the machine-wide coordination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Machine {
    /// Wait before the slot. A wait of `max_wait` or more is reported
    /// without taking the slot.
    Wait(Duration),
    /// Another process holds the lock: try again after [`LOCK_RETRY`].
    Busy,
    /// Coordination unavailable for now: the caller keeps its own slot.
    Off,
}

/// Health of the coordination, shared by the reservations of the process.
#[derive(Debug, Default)]
struct Health {
    /// First and last busy answers of the current contention.
    busy: Option<(Instant, Instant)>,
    /// Coordination suspended until then.
    off_until: Option<Instant>,
    /// A failure was reported and no reservation succeeded since.
    failing: bool,
    /// Both clocks at the previous reservation, to notice the wall clock
    /// being set back.
    last: Option<(Instant, SystemTime)>,
}

/// The slot file of one host.
#[derive(Debug)]
pub(crate) struct SlotFile {
    path: PathBuf,
    health: Mutex<Health>,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl SlotFile {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            health: Mutex::new(Health::default()),
        }
    }

    /// The slot file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    fn health(&self) -> std::sync::MutexGuard<'_, Health> {
        self.health.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves the next machine-wide slot, without ever blocking on the
    /// lock. `now` and `wall` are the same moment on the two clocks.
    pub(crate) fn reserve(
        &self,
        now: Instant,
        wall: SystemTime,
        interval: Duration,
        max_wait: Duration,
    ) -> Machine {
        let stepped_back = {
            let mut h = self.health();
            let back = h.last.is_some_and(|before| set_back(before, now, wall));
            h.last = Some((now, wall));
            if h.off_until.is_some_and(|until| now < until) {
                return Machine::Off;
            }
            back
        };
        if stepped_back {
            #[cfg(feature = "tracing")]
            tracing::info!(
                target: "musicbrainz_api::throttle",
                path = %self.path.display(),
                "the system clock was set back: a slot further than one interval ahead is ignored"
            );
        }
        match self.try_reserve(wall, interval, max_wait, stepped_back) {
            Ok(Some(wait)) => {
                let mut h = self.health();
                h.busy = None;
                h.off_until = None;
                if std::mem::take(&mut h.failing) {
                    #[cfg(feature = "tracing")]
                    tracing::info!(
                        target: "musicbrainz_api::throttle",
                        path = %self.path.display(),
                        "cross-process coordination restored"
                    );
                }
                Machine::Wait(wait)
            }
            Ok(None) => {
                let mut h = self.health();
                let first = match h.busy {
                    Some((first, last)) if now.saturating_duration_since(last) <= BUSY_GAP => first,
                    _ => now,
                };
                h.busy = Some((first, now));
                if now.saturating_duration_since(first) < LOCK_TIMEOUT {
                    return Machine::Busy;
                }
                let e = std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "slot file lock held by another process for too long",
                );
                self.suspend(&mut h, now, &e);
                Machine::Off
            }
            Err(e) => {
                self.suspend(&mut self.health(), now, &e);
                Machine::Off
            }
        }
    }

    /// Falls back to process-only coordination for `RETRY_AFTER`. Only the
    /// first failure of a series is a warning.
    fn suspend(&self, h: &mut Health, now: Instant, e: &std::io::Error) {
        h.busy = None;
        h.off_until = Some(now.checked_add(RETRY_AFTER).unwrap_or(now));
        let first = !std::mem::replace(&mut h.failing, true);
        #[cfg(feature = "tracing")]
        if first {
            tracing::warn!(
                target: "musicbrainz_api::throttle",
                path = %self.path.display(),
                error = %e,
                retry_in_s = RETRY_AFTER.as_secs(),
                "cross-process coordination unavailable; falling back to this process only"
            );
        } else {
            tracing::debug!(
                target: "musicbrainz_api::throttle",
                path = %self.path.display(),
                error = %e,
                "cross-process coordination still unavailable"
            );
        }
        #[cfg(not(feature = "tracing"))]
        let _ = (first, e, &self.path);
    }

    /// `Ok(None)` when another process holds the lock.
    ///
    /// After the wall clock was set back (`stepped_back`), the stored slot
    /// was written on the old time line and may lie up to the size of the
    /// step ahead: it is trusted only up to one interval ahead, instead of
    /// [`MAX_AHEAD_MS`]. Otherwise every request would wait for the step,
    /// or fail on its deadline, until the clock caught up.
    fn try_reserve(
        &self,
        wall: SystemTime,
        interval: Duration,
        max_wait: Duration,
        stepped_back: bool,
    ) -> std::io::Result<Option<Duration>> {
        let mut file = open_slot_file(&self.path)?;
        // Fully qualified: std's inherent `File::try_lock` needs Rust 1.89.
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => {}
            Err(fs4::TryLockError::WouldBlock) => return Ok(None),
            Err(fs4::TryLockError::Error(e)) => return Err(e),
        }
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
            let max_ahead = if stepped_back {
                millis(interval)
            } else {
                MAX_AHEAD_MS
            };
            let (slot, next) = next_slot(read, now_ms, millis(interval), max_ahead);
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
        Ok(Some(wait))
    }
}

/// Opens (or creates) the slot file. On Unix, a missing directory is
/// created private (`0700`) and the file `0600`; a symbolic link is not
/// followed, and anything but a regular file is refused: in a directory
/// others can write to, the file cannot be redirected to one of the user's
/// files and truncated. A file every user may write to is refused too:
/// planted in a shared directory (`/tmp`), it would let anyone push the
/// next slot up to [`MAX_AHEAD_MS`] ahead and hold every request back. A
/// file only its owner or its group may write to, and that this process
/// can still open for writing, is shared on purpose.
fn open_slot_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut dirs = std::fs::DirBuilder::new();
    dirs.recursive(true);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dirs.mode(0o700);
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if let Some(dir) = path.parent() {
        dirs.create(dir)?;
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the slot file is not a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o002 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the slot file is writable by every user",
            ));
        }
    }
    Ok(file)
}

/// Default directory of the slot files: `$XDG_RUNTIME_DIR` on Linux, else
/// the user's cache directory.
pub(crate) fn default_dir() -> Option<PathBuf> {
    default_dir_from(|k| std::env::var_os(k))
}

/// [`default_dir`] with the environment variables read through `var`.
fn default_dir_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let var = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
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

    /// The wait of a reservation, `None` when coordination is off.
    fn reserve(
        f: &SlotFile,
        wall: SystemTime,
        interval: Duration,
        max: Duration,
    ) -> Option<Duration> {
        match f.reserve(Instant::now(), wall, interval, max) {
            Machine::Wait(w) => Some(w),
            Machine::Off => None,
            Machine::Busy => unreachable!("nobody else holds the lock"),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("mb-slot-{name}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn slot_logic() {
        let next = |read, now, interval| next_slot(read, now, interval, MAX_AHEAD_MS);
        assert_eq!(next(None, 1_000, 1_100), (1_000, 2_100));
        // Stored slot in the past: now.
        assert_eq!(next(Some(500), 1_000, 1_100), (1_000, 2_100));
        // Stored slot ahead: wait for it.
        assert_eq!(next(Some(3_000), 1_000, 1_100), (3_000, 4_100));
        // Five minutes ahead (a saturation probe): still waited for.
        assert_eq!(
            next(Some(1_000 + 300_000), 1_000, 1_100),
            (301_000, 302_100)
        );
        // Aberrant (clock jump): ignored.
        assert_eq!(next(Some(1_000 + 601_000), 1_000, 1_100), (1_000, 2_100));
        assert_eq!(
            next(Some(u64::MAX), u64::MAX - 5, 1_100),
            (u64::MAX, u64::MAX)
        );
        // After the clock was set back: one interval ahead at most.
        assert_eq!(
            next_slot(Some(1_000 + 1_100), 1_000, 1_100, 1_100),
            (2_100, 3_200)
        );
        assert_eq!(
            next_slot(Some(1_000 + 480_000), 1_000, 1_100, 1_100),
            (1_000, 2_100)
        );
    }

    #[test]
    fn a_wall_clock_set_back_is_noticed() {
        let (m0, w0) = (Instant::now(), SystemTime::now());
        let s = Duration::from_secs;
        // Both clocks advance together, or the wall clock jumps forward.
        assert!(!set_back((m0, w0), m0 + s(10), w0 + s(10)));
        assert!(!set_back((m0, w0), m0 + s(10), w0 + s(3_600)));
        // Within the tolerance.
        assert!(!set_back((m0, w0), m0 + s(10), w0 + s(9)));
        // Set back by eight minutes, before or after the previous reading.
        assert!(set_back((m0, w0), m0 + s(10), w0 + s(10) - s(480)));
        assert!(set_back((m0, w0), m0 + s(600), w0 + s(120)));
    }

    /// After the wall clock is set back by eight minutes, the slot written
    /// on the old time line does not hold requests back for eight minutes.
    #[test]
    fn a_clock_set_back_does_not_hold_requests_back() {
        let dir = temp_dir("set-back");
        let f = slot_file(&dir, "h");
        let interval = Duration::from_millis(1_100);
        let (m0, w0) = (Instant::now(), SystemTime::now());
        let wait = |mono, wall| match f.reserve(mono, wall, interval, Duration::from_secs(120)) {
            Machine::Wait(w) => w,
            other => unreachable!("{other:?}"),
        };
        assert_eq!(wait(m0, w0), Duration::ZERO);
        // One second later on the monotonic clock, eight minutes earlier on
        // the wall clock: the stored slot is ignored, the request goes now.
        let back = w0 + Duration::from_secs(1) - Duration::from_secs(480);
        assert_eq!(wait(m0 + Duration::from_secs(1), back), Duration::ZERO);
        // The file is on the new time line again: spacing as usual.
        let then = back + Duration::from_millis(100);
        assert_eq!(
            wait(m0 + Duration::from_millis(1_100), then),
            Duration::from_millis(1_000)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn consecutive_reservations_are_spaced() {
        let dir = temp_dir("spaced");
        let f = slot_file(&dir, "https://musicbrainz.org:443");
        assert!(f.path.ends_with("https___musicbrainz.org_443.slot"));
        let wall = SystemTime::now();
        let interval = Duration::from_millis(1_100);
        let waits: Vec<_> = (0..3)
            .map(|_| reserve(&f, wall, interval, Duration::MAX).unwrap())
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
            reserve(&f, wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );
        for _ in 0..5 {
            assert_eq!(reserve(&f, wall, interval, interval), Some(interval));
        }
        assert_eq!(reserve(&f, wall, interval, Duration::MAX), Some(interval));
        assert_eq!(
            reserve(&f, wall, interval, Duration::MAX),
            Some(interval * 2)
        );
        // A free slot is taken even with no time left.
        let later = wall + interval * 10;
        assert_eq!(
            reserve(&f, later, interval, Duration::ZERO),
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
            reserve(&f, wall, Duration::from_secs(1), Duration::MAX),
            Some(Duration::ZERO)
        );
        // A slot one hour ahead (another machine's clock): ignored.
        let ahead = millis(wall.duration_since(UNIX_EPOCH).unwrap()) + 3_600_000;
        std::fs::write(&f.path, ahead.to_le_bytes()).unwrap();
        assert_eq!(
            reserve(&f, wall, Duration::from_secs(1), Duration::MAX),
            Some(Duration::ZERO)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A held lock answers `Busy` at once; held for `LOCK_TIMEOUT`, it
    /// suspends coordination for `RETRY_AFTER`, then the file is tried again.
    #[test]
    fn a_held_lock_is_busy_then_suspends_coordination() {
        let dir = temp_dir("lock");
        let f = slot_file(&dir, "h");
        let wall = SystemTime::now();
        let interval = Duration::from_secs(1);
        assert_eq!(
            reserve(&f, wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );
        let holder = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&f.path)
            .unwrap();
        fs4::FileExt::lock(&holder).unwrap();
        let t0 = Instant::now();
        let step = Duration::from_millis(50);
        let mut now = t0;
        while now < t0 + LOCK_TIMEOUT {
            assert_eq!(f.reserve(now, wall, interval, Duration::MAX), Machine::Busy);
            now += step;
        }
        assert_eq!(f.reserve(now, wall, interval, Duration::MAX), Machine::Off);
        fs4::FileExt::unlock(&holder).unwrap();
        // Suspended, even though the lock is free again.
        let resumed = now + RETRY_AFTER;
        let suspended = now + RETRY_AFTER.saturating_sub(step);
        assert_eq!(
            f.reserve(suspended, wall, interval, Duration::MAX),
            Machine::Off
        );
        // Tried again: the slot taken before the contention is still there.
        assert_eq!(
            f.reserve(resumed, wall, interval, Duration::MAX),
            Machine::Wait(interval)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Busy answers further apart than `BUSY_GAP` start a new contention.
    #[test]
    fn separate_contentions_do_not_add_up() {
        let dir = temp_dir("contentions");
        let f = slot_file(&dir, "h");
        let wall = SystemTime::now();
        let interval = Duration::from_secs(1);
        assert_eq!(
            reserve(&f, wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );
        let holder = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&f.path)
            .unwrap();
        fs4::FileExt::lock(&holder).unwrap();
        let t0 = Instant::now();
        let mut now = t0;
        for _ in 0..10 {
            assert_eq!(f.reserve(now, wall, interval, Duration::MAX), Machine::Busy);
            now += LOCK_TIMEOUT;
        }
        fs4::FileExt::unlock(&holder).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The default directory, from a fixed environment: never from the
    /// one the tests run in.
    #[test]
    fn default_dir_follows_the_platform_variables() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(name, _)| *name == k)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        assert_eq!(default_dir_from(env(&[])), None);
        // An empty variable counts as unset.
        assert_eq!(
            default_dir_from(env(&[("HOME", ""), ("LOCALAPPDATA", "")])),
            None
        );
        let all = env(&[
            ("HOME", "/home/u"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("XDG_CACHE_HOME", "/home/u/.xdg-cache"),
        ]);
        let expected = if cfg!(target_os = "macos") {
            PathBuf::from("/home/u/Library/Caches")
        } else if cfg!(windows) {
            PathBuf::from(r"C:\Users\u\AppData\Local")
        } else {
            PathBuf::from("/run/user/1000")
        };
        assert_eq!(
            default_dir_from(all),
            Some(expected.join("musicbrainz-api"))
        );
        if !cfg!(any(target_os = "macos", windows)) {
            let cache = env(&[
                ("HOME", "/home/u"),
                ("XDG_CACHE_HOME", "/home/u/.xdg-cache"),
            ]);
            assert_eq!(
                default_dir_from(cache),
                Some(PathBuf::from("/home/u/.xdg-cache/musicbrainz-api"))
            );
            let home = env(&[("HOME", "/home/u")]);
            assert_eq!(
                default_dir_from(home),
                Some(PathBuf::from("/home/u/.cache/musicbrainz-api"))
            );
        }
    }

    /// A symbolic link in place of the slot file is not followed: the
    /// target is left untouched and coordination is suspended. New files
    /// and directories are private.
    #[cfg(unix)]
    #[test]
    fn the_slot_file_is_private_and_never_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("private");
        let f = slot_file(&dir.join("sub"), "h");
        let wall = SystemTime::now();
        let interval = Duration::from_secs(1);
        assert_eq!(
            reserve(&f, wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.join("sub")), 0o700);
        assert_eq!(mode(&f.path), 0o600);

        let victim = dir.join("victim");
        std::fs::write(&victim, b"precious data").unwrap();
        let linked = slot_file(&dir, "linked");
        std::os::unix::fs::symlink(&victim, &linked.path).unwrap();
        assert_eq!(
            linked.reserve(Instant::now(), wall, interval, Duration::MAX),
            Machine::Off
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"precious data");

        // Writable by every user (planted in a shared directory): refused,
        // and left as it is.
        let planted = slot_file(&dir, "planted");
        std::fs::write(&planted.path, u64::MAX.to_le_bytes()).unwrap();
        std::fs::set_permissions(&planted.path, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(
            planted.reserve(Instant::now(), wall, interval, Duration::MAX),
            Machine::Off
        );
        assert_eq!(
            std::fs::read(&planted.path).unwrap(),
            u64::MAX.to_le_bytes()
        );
        // Shared with a group on purpose: used.
        let grouped = slot_file(&dir, "grouped");
        std::fs::write(&grouped.path, b"").unwrap();
        std::fs::set_permissions(&grouped.path, std::fs::Permissions::from_mode(0o660)).unwrap();
        assert_eq!(
            reserve(&grouped, wall, interval, Duration::MAX),
            Some(Duration::ZERO)
        );

        // Not a regular file: refused.
        let not_a_file = slot_file(&dir, "dir");
        std::fs::create_dir(&not_a_file.path).unwrap();
        assert_eq!(
            not_a_file.reserve(Instant::now(), wall, interval, Duration::MAX),
            Machine::Off
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A directory that cannot be created (a regular file holds its place:
    /// this fails for every user, root included) suspends coordination for
    /// `RETRY_AFTER`, then the file is tried again.
    #[test]
    fn an_unusable_directory_suspends_then_retries() {
        let dir = temp_dir("blocked");
        std::fs::write(&dir, b"").unwrap();
        let f = slot_file(&dir, "h");
        let wall = SystemTime::now();
        let interval = Duration::from_secs(1);
        let t0 = Instant::now();
        assert_eq!(f.reserve(t0, wall, interval, Duration::MAX), Machine::Off);
        std::fs::remove_file(&dir).unwrap();
        // Suspended for `RETRY_AFTER`, even once usable again.
        let suspended = t0 + RETRY_AFTER.saturating_sub(Duration::from_millis(1));
        assert_eq!(
            f.reserve(suspended, wall, interval, Duration::MAX),
            Machine::Off
        );
        assert_eq!(
            f.reserve(t0 + RETRY_AFTER, wall, interval, Duration::MAX),
            Machine::Wait(Duration::ZERO)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
