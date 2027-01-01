use crate::error::{Error, Shared};
use cleanup_next_issue_getter::state::{self, utc_day};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use cleanup_next_issue_getter::state::Json;

/// The three state files of today's run.
pub struct Files {
    pub state: PathBuf,
    pub at: PathBuf,
    pub ready: PathBuf,
}

/// Open the state files. The day comes from the run file while the run is active.
pub fn open() -> Result<Files, Error> {
    let dir = match env::var("REIN_PROJECT_CLEANUP_STATE")
        .ok()
        .filter(|v| !v.is_empty())
    {
        Some(dir) => PathBuf::from(dir),
        None => state::home()?.join(".config/rein/project-cleanup"),
    };
    fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|cause| Shared::Clock { cause })?
        .as_secs();
    let mut day = utc_day(now);
    // shortcut: a run with no record for 6 hours counts as over, upgrade when a pass can wait longer than that between records.
    let run = dir.join("run");
    // No run file means no run. Any other failure is reported, so the day is never guessed.
    let fresh = match fs::metadata(&run).and_then(|m| m.modified()) {
        Ok(at) => at
            .elapsed()
            .is_ok_and(|age| age < Duration::from_secs(360 * 60)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(source) => return Err(Error::io(&run, source)),
    };
    if fresh {
        let text = fs::read_to_string(&run).map_err(|source| Error::io(&run, source))?;
        let d = text.trim_end_matches('\n');
        if !d.is_empty() {
            day = d.to_string();
        }
    }

    let files = Files {
        state: dir.join(format!("{day}.json")),
        at: dir.join(format!("{day}.at.json")),
        ready: dir.join(format!("{day}.ready.json")),
    };
    for path in [&files.state, &files.at, &files.ready] {
        if !path.exists() {
            fs::write(path, "{}").map_err(|source| Error::io(path, source))?;
        }
    }
    Ok(files)
}

/// Read a state or cache file. It must hold one JSON object; `what` names it in the error.
pub fn read(path: &Path, what: &'static str) -> Result<Json, Error> {
    Ok(state::read(path, what)?)
}

/// Write a state file through a temporary file, so a crash never leaves half a file.
pub fn write(path: &Path, map: &Json) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(map).map_err(|source| Error::Json { source })?;
    fs::write(&tmp, text).map_err(|source| Error::io(&tmp, source))?;
    fs::rename(&tmp, path).map_err(|source| Error::io(path, source))
}
