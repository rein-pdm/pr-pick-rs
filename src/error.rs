//! The picker's errors. Each has a code, and every report uses one line format.

use std::path::PathBuf;
use thiserror::Error as ThisError;

#[derive(Debug, ThisError)]
pub enum Error {
    #[error(
        "bad target {raw}. Expected owner, owner/repo, or a github.com URL of one, with letters, digits, '.', '_' or '-'"
    )]
    BadTarget { raw: String },
    #[error("HOME is not set. Set HOME, or set REIN_PROJECT_CLEANUP_STATE and REIN_PR_STATE_SH")]
    NoHome,
    #[error("cannot run gh for {target}: {source}. Install the GitHub CLI and put gh on PATH")]
    GhSpawn {
        target: String,
        source: std::io::Error,
    },
    #[error(
        "gh failed for {target} ({status}): {stderr}. Run `gh auth status`, then check the target"
    )]
    GhFailed {
        target: String,
        status: std::process::ExitStatus,
        stderr: String,
    },
    #[error("gh printed invalid JSON for {target}: {source}. Update the GitHub CLI")]
    GhParse {
        target: String,
        source: serde_json::Error,
    },
    #[error("cannot use {}: {source}. Check that the path exists and that it can be read and written", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("system clock is before 1970: {source}. Set the clock to the current time")]
    Clock { source: std::time::SystemTimeError },
    #[error("{} is not valid JSON: {source}. Fix the file, or delete it to start the day again", path.display())]
    StateParse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{}: entry for {url} {detail}. Expected a string such as \"reviewed:1\". Fix that entry, or delete the file to start the day again", path.display())]
    StateEntry {
        path: PathBuf,
        url: String,
        detail: String,
    },
    #[error("{} is not a JSON object. Expected {{\"<pull request url>\": value}}. Fix the file, or delete it to start the day again", path.display())]
    StateNotObject { path: PathBuf },
    #[error("cannot encode state for {}: {source}. This is a bug in pr-pick-rs; report it", path.display())]
    Encode {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{detail} for {url} from {}. Expected a JSON object with a string task. Fix the script, or set REIN_PR_STATE_SH", script.display())]
    PrState {
        script: PathBuf,
        url: String,
        detail: String,
    },
}

impl Error {
    /// The stable code of this error, printed in every report line.
    pub fn code(&self) -> &'static str {
        match self {
            Error::BadTarget { .. } => "E_BAD_TARGET",
            Error::NoHome => "E_NO_HOME",
            Error::Io { .. } | Error::Encode { .. } => "E_IO",
            Error::Clock { .. } => "E_CLOCK",
            Error::StateNotObject { .. } | Error::StateParse { .. } => "E_STATE_NOT_OBJECT",
            Error::GhSpawn { .. } | Error::GhFailed { .. } => "E_GH",
            Error::GhParse { .. } => "E_GH_PARSE",
            Error::StateEntry { .. } => "E_STATE_ENTRY",
            Error::PrState { .. } => "E_PR_STATE",
        }
    }
}

/// Print one report line: `pr-pick-rs: <level>: <code>: <message>`.
pub fn report(level: &str, err: &Error) {
    eprintln!("pr-pick-rs: {level}: {}: {err}", err.code());
}

/// Join the lines of captured output into one line, for a report.
pub fn one_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
