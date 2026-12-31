use crate::error::{Error, Shared};
use cleanup_next_issue_getter::state::{self, utc_day};
use std::{
    env, fs,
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

pub fn home() -> PathBuf {
    env::var("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Open the state files. The day comes from the run file while the run is active.
pub fn open() -> Result<Files, Error> {
    let dir = env::var("REIN_PROJECT_CLEANUP_STATE")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config/rein/project-cleanup"));
    fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|cause| Shared::Clock { cause })?
        .as_secs();
    let mut day = utc_day(now);
    // shortcut: a run with no record for 6 hours counts as over, upgrade when a pass can wait longer than that between records.
    let run = dir.join("run");
    if modified_within(&run, Duration::from_secs(360 * 60)) {
        if let Ok(text) = fs::read_to_string(&run) {
            let d = text.trim_end_matches('\n');
            if !d.is_empty() {
                day = d.to_string();
            }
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

fn modified_within(path: &Path, limit: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < limit)
}

/// Read a state file. It must hold one JSON object.
pub fn read(path: &Path) -> Result<Json, Error> {
    Ok(state::read(path, "record of picks")?)
}

/// Read a cache file. A bad file gets its own line that names the file kind and what a delete loses.
pub fn read_cache(path: &Path, what: &'static str, on_delete: &'static str) -> Result<Json, Error> {
    state::read(path, what).map_err(|error| match error {
        Shared::NotObject { path, detail, .. } => Error::BadCache { path, what, on_delete, detail },
        other => other.into(),
    })
}

/// Write a state file through a temporary file, so a crash never leaves half a file.
pub fn write(path: &Path, map: &Json) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(map).map_err(|source| Error::Json { source })?;
    fs::write(&tmp, text).map_err(|source| Error::io(&tmp, source))?;
    fs::rename(&tmp, path).map_err(|source| Error::io(path, source))
}
