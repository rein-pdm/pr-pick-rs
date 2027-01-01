use crate::error::Error;
use cleanup_next_issue_getter::state;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub use cleanup_next_issue_getter::state::Json;

/// The three state files of today's run.
pub struct Files {
    pub state: PathBuf,
    pub at: PathBuf,
    pub ready: PathBuf,
}

/// Open the state files. The getter picks the day and creates the record of picks.
pub fn open() -> Result<Files, Error> {
    let state = state::open()?;
    let files = Files {
        at: state.with_extension("at.json"),
        ready: state.with_extension("ready.json"),
        state,
    };
    for path in [&files.at, &files.ready] {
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
