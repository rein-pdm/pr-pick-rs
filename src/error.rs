//! Every failure of a run. `code()` is stable; `Display` is the one stderr line.
pub use cleanup_next_issue_getter::error::Error as Shared;
use std::path::{Path, PathBuf};

/// The shared failures, plus the ones that only the picker has.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PR_STATE_SH, the merge-ready checks were skipped (E_NO_PR_STATE_HOME)"
    )]
    NoPrStateHome,
    #[error(
        "pr-pick-rs: pr-state.sh failed for {url}, it is not merge-ready in this run, fix the cause or set REIN_PR_STATE_SH (E_PR_STATE): {detail}"
    )]
    PrState { url: String, detail: String },
    #[error("pr-pick-rs: cannot write the result to stdout (E_WRITE_OUTPUT): {source}")]
    WriteOutput { source: std::io::Error },
    #[error(
        "pr-pick-rs: could not start a thread, free system resources and run again (E_THREAD_SPAWN): {source}"
    )]
    ThreadSpawn { source: std::io::Error },
    #[error(
        "pr-pick-rs: a worker thread panicked, report this bug at https://github.com/rein-pdm/pr-pick-rs/issues (E_WORKER_PANIC): {detail}"
    )]
    WorkerPanic { detail: String },
    #[error("pr-pick-rs: {0}")]
    Shared(Shared),
    #[error(
        "pr-pick-rs: could not encode JSON, report this bug at https://github.com/rein-pdm/pr-pick-rs/issues (E_JSON): {source}"
    )]
    Json { source: serde_json::Error },
    #[error(
        "pr-pick-rs: state of {url} in {} is not a string, fix or remove its entry in that file (E_STATE_NOT_STRING)",
        .file.display()
    )]
    NotString { url: String, file: PathBuf },
    #[error(
        "pr-pick-rs: bad pass count in the state of {url} in {}, fix or remove its entry in that file (E_BAD_PASS): {entry}: {source}",
        .file.display()
    )]
    BadPass {
        url: String,
        file: PathBuf,
        entry: String,
        source: std::num::ParseIntError,
    },
}

// Not `#[from]`: that makes the getter's error, which names the getter, the `source()`.
impl From<Shared> for Error {
    fn from(error: Shared) -> Self {
        Error::Shared(error)
    }
}

impl Error {
    pub fn io(path: &Path, source: std::io::Error) -> Self {
        Shared::io(path, source).into()
    }

    // code() is read by the tests only; the printed line already holds the code.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn code(&self) -> &'static str {
        match self {
            Error::NoPrStateHome => "E_NO_PR_STATE_HOME",
            Error::PrState { .. } => "E_PR_STATE",
            Error::WriteOutput { .. } => "E_WRITE_OUTPUT",
            Error::ThreadSpawn { .. } => "E_THREAD_SPAWN",
            Error::WorkerPanic { .. } => "E_WORKER_PANIC",
            Error::Shared(error) => error.code(),
            Error::Json { .. } => "E_JSON",
            Error::NotString { .. } => "E_STATE_NOT_STRING",
            Error::BadPass { .. } => "E_BAD_PASS",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Shared};
    use std::error::Error as _;
    use std::{
        io,
        time::{Duration, UNIX_EPOCH},
    };

    #[test]
    fn codes_and_lines_are_stable() {
        let clock = || {
            UNIX_EPOCH
                .duration_since(UNIX_EPOCH + Duration::from_secs(5))
                .unwrap_err()
        };
        let parse = || serde_json::from_str::<u8>("x").unwrap_err();
        let cases = [
            (
                Shared::BadTarget { target: "x".into() }.into(),
                "E_BAD_TARGET",
                "pr-pick-rs: target \"x\" is not an owner, owner/repo or GitHub URL, pass one of these forms (E_BAD_TARGET)".to_string(),
            ),
            (
                Error::io("/p".as_ref(), io::Error::other("denied")),
                "E_IO",
                "pr-pick-rs: could not use /p, fix the cause and run again (E_IO): denied".to_string(),
            ),
            (
                Shared::Clock { cause: clock() }.into(),
                "E_CLOCK",
                format!("pr-pick-rs: system clock is before 1970, set the system clock (E_CLOCK): {}", clock()),
            ),
            (
                Shared::NotObject { path: "/s".into(), what: "record of picks", detail: "d".into() }.into(),
                "E_STATE_NOT_OBJECT",
                "pr-pick-rs: /s is not a valid record of picks. Fix the file, or delete it (the data in it is lost) (E_STATE_NOT_OBJECT): d".to_string(),
            ),
            (
                Shared::NoHome.into(),
                "E_NO_HOME",
                "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PROJECT_CLEANUP_STATE (E_NO_HOME)".to_string(),
            ),
            (
                Error::Json { source: parse() },
                "E_JSON",
                format!("pr-pick-rs: could not encode JSON, report this bug at https://github.com/rein-pdm/pr-pick-rs/issues (E_JSON): {}", parse()),
            ),
            (
                Shared::GhSpawn { target: "o".into(), cause: io::Error::other("missing") }.into(),
                "E_GH_SPAWN",
                "pr-pick-rs: could not run gh for o, fix the cause and run again (E_GH_SPAWN): missing".to_string(),
            ),
            (
                Shared::GhExit { target: "o".into(), status: Default::default() }.into(),
                "E_GH",
                format!("pr-pick-rs: gh failed for o, see the gh message above (E_GH): {}", std::process::ExitStatus::default()),
            ),
            (
                Shared::GhParse { target: "o/r".into(), what: "pull request list", kind: "invalid JSON syntax", line: 1, column: 1 }.into(),
                "E_GH_PARSE",
                "pr-pick-rs: gh output for o/r is not the expected pull request list JSON, update gh and run again (E_GH_PARSE): invalid JSON syntax at line 1 column 1".to_string(),
            ),
            (
                Error::NotString { url: "/u".into(), file: "/s".into() },
                "E_STATE_NOT_STRING",
                "pr-pick-rs: state of /u in /s is not a string, fix or remove its entry in that file (E_STATE_NOT_STRING)".to_string(),
            ),
            (
                Error::BadPass { url: "/u".into(), file: "/s".into(), entry: "reviewed:x".into(), source: "x".parse::<u64>().unwrap_err() },
                "E_BAD_PASS",
                "pr-pick-rs: bad pass count in the state of /u in /s, fix or remove its entry in that file (E_BAD_PASS): reviewed:x: invalid digit found in string".to_string(),
            ),
            (
                Error::WriteOutput { source: io::Error::other("closed") },
                "E_WRITE_OUTPUT",
                "pr-pick-rs: cannot write the result to stdout (E_WRITE_OUTPUT): closed".to_string(),
            ),
            (
                Error::NoPrStateHome,
                "E_NO_PR_STATE_HOME",
                "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PR_STATE_SH, the merge-ready checks were skipped (E_NO_PR_STATE_HOME)".to_string(),
            ),
        ];
        for (err, code, line) in cases.into_iter().chain([
            (
                Error::PrState { url: "/u".into(), detail: "d".into() },
                "E_PR_STATE",
                "pr-pick-rs: pr-state.sh failed for /u, it is not merge-ready in this run, fix the cause or set REIN_PR_STATE_SH (E_PR_STATE): d".to_string(),
            ),
            (
                Error::ThreadSpawn { source: io::Error::other("no threads") },
                "E_THREAD_SPAWN",
                "pr-pick-rs: could not start a thread, free system resources and run again (E_THREAD_SPAWN): no threads".to_string(),
            ),
            (
                Error::WorkerPanic { detail: "boom".into() },
                "E_WORKER_PANIC",
                "pr-pick-rs: a worker thread panicked, report this bug at https://github.com/rein-pdm/pr-pick-rs/issues (E_WORKER_PANIC): boom".to_string(),
            ),
        ]) {
            assert_eq!(err.code(), code);
            assert_eq!(err.to_string(), line);
            assert!(
                err.source()
                    .is_none_or(|c| !c.to_string().starts_with("cleanup-next-issue-getter:"))
            );
        }
    }
}
