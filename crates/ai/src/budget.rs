//! The agent budget: how many pictures and seconds of video scripts, agents, the CLI and MCP may
//! generate. The default is zero. The person's own actions are never limited.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Who asked for the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// The person, through the UI: never limited.
    Person,
    /// A script, agent, CLI or MCP call: limited by the budget.
    Agent,
}

/// An amount of generation work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub images: u32,
    pub video_seconds: u32,
}

/// Work charged to the agent budget for a job in flight. The work is counted as used the moment
/// it is reserved (so a process that dies mid-job never leaves work uncounted); give it back with
/// [`Budget::release`] only when nothing was sent. A `Person` reservation holds zero work.
#[derive(Debug, PartialEq, Eq)]
pub struct Reservation {
    pub work: Work,
    /// The `last_reset_day` the work was charged under: a reset since then already cleared it.
    reset_day: i64,
}

/// The limits the person set and what has been spent. Saved as `<data dir>/ai-budget.json`, which
/// every FilmCraft process (the window, the CLI, MCP sessions) reads and writes under a lock
/// ([`Budget::update`]), so together they never spend more than the limits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budget {
    /// Pictures agents may make.
    pub images: u32,
    /// Seconds of video agents may make.
    pub video_seconds: u32,
    /// Spent, including jobs still in flight.
    pub used_images: u32,
    pub used_video_seconds: u32,
    /// Clear `used_*` when a new day starts.
    pub daily_reset: bool,
    /// The day (see [`today`]) the used amounts were last cleared.
    pub last_reset_day: i64,
}

/// Where the budget is kept: `<data dir>/ai-budget.json` (see [`data_dir`]).
pub fn budget_path() -> PathBuf {
    data_dir().join("ai-budget.json")
}

/// A data folder a test put in place of the real one.
static TEST_DATA_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Uses `dir` as the data folder from now on (the budget file, and the AI Generated folder of an
/// unsaved project), so tests never touch the real one.
#[doc(hidden)]
pub fn set_data_dir_for_tests(dir: PathBuf) {
    *TEST_DATA_DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir);
}

/// FilmCraft's data folder, the one its other app data uses
/// (`filmcraft_engine::autosave::default_data_dir`). When none can be found, a `FilmCraft` folder
/// in the system temp directory is used, never the working directory.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = TEST_DATA_DIR.lock().unwrap_or_else(PoisonError::into_inner).clone() {
        return dir;
    }
    filmcraft_engine::autosave::default_data_dir().unwrap_or_else(|| std::env::temp_dir().join("FilmCraft"))
}

/// Today as a day number: whole days since 1970-01-01 in UTC.
pub fn today() -> i64 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    i64::try_from(secs / 86_400).unwrap_or(0)
}

/// The work a tool call costs: one picture for `generate-image`, else the clip length in seconds
/// (5 when not given).
pub fn work_for(tool: &str, seconds: Option<u32>) -> Work {
    if tool == "generate-image" { Work { images: 1, video_seconds: 0 } } else { Work { images: 0, video_seconds: seconds.unwrap_or(5) } }
}

/// How long [`Budget::update`] waits for another process to finish with the budget file.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// A lock file older than this was left by a process that died while holding it.
const STALE_LOCK: Duration = Duration::from_secs(30);

/// The budget file's lock, held while one process reads, changes and writes it. Removed on drop.
struct FileLock(PathBuf);

impl FileLock {
    /// Creates `<path>.lock`, waiting up to [`LOCK_WAIT`] while another process holds it. A lock
    /// older than [`STALE_LOCK`] is broken.
    fn take(path: &Path) -> io::Result<FileLock> {
        let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".lock");
        let lock = path.with_file_name(name);
        let t0 = Instant::now();
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
                Ok(_) => return Ok(FileLock(lock)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists || e.kind() == io::ErrorKind::PermissionDenied => {
                    let age = fs::metadata(&lock).and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok());
                    if age.is_some_and(|a| a > STALE_LOCK) {
                        let _ = fs::remove_file(&lock);
                        continue;
                    }
                    if t0.elapsed() > LOCK_WAIT {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, format!("{} is held by another FilmCraft process", lock.display())));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Numbers this process's temporary budget files, so two threads never write the same one.
static TMP_SERIAL: AtomicU64 = AtomicU64::new(0);

impl Budget {
    /// Reads the budget; a missing or unreadable file gives the zero default.
    pub fn load(path: &Path) -> Budget {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Writes the budget to a temporary file next to `path` (named for this process and call),
    /// flushes it to disk, then renames it into place. Call it through [`Budget::update`] when
    /// another process may be changing the file too.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(dir) = dir {
            fs::create_dir_all(dir)?;
        }
        let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(format!(".{}.{}.tmp", std::process::id(), TMP_SERIAL.fetch_add(1, Ordering::Relaxed)));
        let tmp = path.with_file_name(name);
        let result = write_synced(&tmp, &json).and_then(|()| rename_retrying(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Reads the file at `path` fresh, lets `change` change it, and writes it back when it
    /// changed, all under a lock on the file shared by every FilmCraft process. Returns the
    /// budget as saved and what `change` returned.
    ///
    /// # Errors
    /// The lock could not be taken (another process held it too long) or the file not written;
    /// then nothing was saved.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Budget) -> T) -> io::Result<(Budget, T)> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let _lock = FileLock::take(path)?;
        let before = Budget::load(path);
        let mut b = before.clone();
        let out = change(&mut b);
        if b != before {
            b.save(path)?;
        }
        Ok((b, out))
    }

    /// [`reserve`](Self::reserve) against the file at `path`, read fresh and saved under its lock,
    /// so the limits hold across processes. `Person` touches no file. Returns the budget as saved
    /// (`None` for `Person`).
    ///
    /// # Errors
    /// Over the budget, or the file could not be read and written (then nothing is reserved).
    pub fn reserve_at(path: &Path, caller: Caller, w: Work, today: i64) -> Result<(Reservation, Option<Budget>), String> {
        if caller == Caller::Person {
            return Ok((Reservation { work: Work::default(), reset_day: 0 }, None));
        }
        match Budget::update(path, |b| b.reserve(caller, w, today)) {
            Ok((b, Ok(r))) => Ok((r, Some(b))),
            Ok((_, Err(e))) => Err(e),
            Err(e) => Err(format!("The agent budget could not be read or saved, so nothing was sent: {e}")),
        }
    }

    /// [`release`](Self::release) against the file at `path`, under its lock. Returns the budget
    /// as saved (`None` when there was nothing to give back).
    ///
    /// # Errors
    /// The file could not be read and written.
    pub fn release_at(path: &Path, r: Reservation) -> io::Result<Option<Budget>> {
        if r.work == Work::default() {
            return Ok(None);
        }
        Budget::update(path, |b| b.release(r)).map(|(b, ())| Some(b))
    }

    /// Charges `w` for a job. `Person` always succeeds and charges nothing. `Agent` first applies
    /// the daily reset, then fails when used + `w` would pass either limit; otherwise `w` is
    /// counted as used at once.
    pub fn reserve(&mut self, caller: Caller, w: Work, today: i64) -> Result<Reservation, String> {
        if caller == Caller::Person {
            return Ok(Reservation { work: Work::default(), reset_day: 0 });
        }
        if self.daily_reset && today > self.last_reset_day {
            self.reset(today);
        }
        let (left_images, left_seconds) = self.left();
        if w.images > left_images || w.video_seconds > left_seconds {
            return Err(format!(
                "over the AI budget for agents: {left_images} pictures and {left_seconds} s of video left (set it in Settings › AI Integrations)"
            ));
        }
        self.used_images = self.used_images.saturating_add(w.images);
        self.used_video_seconds = self.used_video_seconds.saturating_add(w.video_seconds);
        Ok(Reservation { work: w, reset_day: self.last_reset_day })
    }

    /// The job was submitted (even if cancelled later, the provider may bill): it stays charged.
    /// The work was already counted by [`reserve`](Self::reserve), so nothing changes.
    pub fn commit(&mut self, r: Reservation) {
        let _ = r;
    }

    /// Nothing was sent: give the work back. Work charged before the last reset was already
    /// cleared by it and is not given back twice.
    pub fn release(&mut self, r: Reservation) {
        if r.reset_day != self.last_reset_day {
            return;
        }
        self.used_images = self.used_images.saturating_sub(r.work.images);
        self.used_video_seconds = self.used_video_seconds.saturating_sub(r.work.video_seconds);
    }

    /// Clears what has been used and marks `today` as the last reset.
    pub fn reset(&mut self, today: i64) {
        self.used_images = 0;
        self.used_video_seconds = 0;
        self.last_reset_day = today;
    }

    /// Pictures and seconds still free (limit minus used).
    pub fn left(&self) -> (u32, u32) {
        (self.images.saturating_sub(self.used_images), self.video_seconds.saturating_sub(self.used_video_seconds))
    }
}

/// Writes `data` to a new file at `path` and flushes it to disk.
fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Renames `from` over `to`, trying again for a moment while another process is reading `to`
/// (Windows refuses to replace a file that is open).
fn rename_retrying(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            r => return r,
        }
    }
}
