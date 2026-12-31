//! The picker's errors. Each has a code, and every report uses one line format.

use std::path::PathBuf;
use thiserror::Error as ThisError;

#[derive(Debug, ThisError)]
pub enum Error {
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
