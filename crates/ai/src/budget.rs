//! The agent budget: how many pictures and seconds of video scripts, agents, the CLI and MCP may
//! generate. The default is zero. The person's own actions are never limited.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Work held for a job that is in flight; give it back to [`Budget::commit`] or [`Budget::release`].
/// A `Person` reservation holds zero work.
#[derive(Debug, PartialEq, Eq)]
pub struct Reservation(pub Work);

/// The limits the person set and what has been spent. Saved as `<data dir>/ai-budget.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budget {
    /// Pictures agents may make.
    pub images: u32,
    /// Seconds of video agents may make.
    pub video_seconds: u32,
    pub used_images: u32,
    pub used_video_seconds: u32,
    /// Work reserved by jobs in flight.
    pub reserved: Work,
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

impl Budget {
    /// Reads the budget; a missing or unreadable file gives the zero default. Holds for jobs in
    /// flight are not kept across a restart (a crash would leave them stuck), so `reserved` is
    /// always zero after loading.
    pub fn load(path: &Path) -> Budget {
        let mut b: Budget = fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        b.reserved = Work::default();
        b
    }

    /// Writes the budget to a temporary file next to `path`, then renames it into place.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(dir) = dir {
            fs::create_dir_all(dir)?;
        }
        let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".tmp");
        let tmp = path.with_file_name(name);
        let result = fs::write(&tmp, json).and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Holds `w` for a job. `Person` always succeeds and holds nothing. `Agent` first applies the
    /// daily reset, then fails when used + reserved + `w` would pass either limit.
    pub fn reserve(&mut self, caller: Caller, w: Work, today: i64) -> Result<Reservation, String> {
        if caller == Caller::Person {
            return Ok(Reservation(Work::default()));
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
        self.reserved.images = self.reserved.images.saturating_add(w.images);
        self.reserved.video_seconds = self.reserved.video_seconds.saturating_add(w.video_seconds);
        Ok(Reservation(w))
    }

    /// The job was submitted (even if cancelled later, the provider may bill): reserved becomes used.
    pub fn commit(&mut self, r: Reservation) {
        self.drop_reserved(r.0);
        self.used_images = self.used_images.saturating_add(r.0.images);
        self.used_video_seconds = self.used_video_seconds.saturating_add(r.0.video_seconds);
    }

    /// Nothing was sent: give the reservation back.
    pub fn release(&mut self, r: Reservation) {
        self.drop_reserved(r.0);
    }

    /// Clears what has been used and marks `today` as the last reset.
    pub fn reset(&mut self, today: i64) {
        self.used_images = 0;
        self.used_video_seconds = 0;
        self.last_reset_day = today;
    }

    /// Pictures and seconds still free (limit minus used minus reserved).
    fn left(&self) -> (u32, u32) {
        (
            self.images.saturating_sub(self.used_images).saturating_sub(self.reserved.images),
            self.video_seconds.saturating_sub(self.used_video_seconds).saturating_sub(self.reserved.video_seconds),
        )
    }

    fn drop_reserved(&mut self, w: Work) {
        self.reserved.images = self.reserved.images.saturating_sub(w.images);
        self.reserved.video_seconds = self.reserved.video_seconds.saturating_sub(w.video_seconds);
    }
}
