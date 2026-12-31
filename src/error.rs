//! Every failure of a run. `code()` is stable; `Display` is the one stderr line.
pub use cleanup_next_issue_getter::error::Error as Shared;
use std::path::Path;

/// The shared failures, plus the ones that only the picker has.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("pr-pick-rs: {}", sentence(.0))]
    Shared(Shared),
    /// A shared `gh` failure of a repo's pull request refs, not of a target.
    #[error("pr-pick-rs: gh failed for repo {repo}")]
    Refs { repo: String, error: Shared },
    #[error("pr-pick-rs: {source}")]
    Json { source: serde_json::Error },
    #[error("pr-pick-rs: state of {url} is not a string")]
    NotString { url: String },
    #[error("pr-pick-rs: bad pass count in {entry}")]
    BadPass { entry: String },
}

// Not `#[from]`: that makes the getter's error, which names the getter, the `source()`.
impl From<Shared> for Error {
    fn from(error: Shared) -> Self {
        Error::Shared(error)
    }
}

/// The picker's own words for a shared failure.
fn sentence(err: &Shared) -> String {
    match err {
        Shared::BadTarget { target } => format!("bad target {target}"),
        Shared::NoHome => "HOME is not set or is empty".to_string(),
        Shared::Io { path, cause } => format!("{path}: {cause}"),
        Shared::Clock { cause } => format!("clock: {cause}"),
        Shared::NotObject { path, .. } => format!("{path} is not a JSON object"),
        Shared::GhSpawn { target, .. } | Shared::GhExit { target, .. } | Shared::GhParse { target, .. } => {
            format!("gh failed for target {target}")
        }
        // The getter's enum is non-exhaustive. The picker never builds the rest.
        other => other.to_string(),
    }
}

impl Error {
    pub fn io(path: &Path, source: std::io::Error) -> Self {
        Shared::io(path, source).into()
    }

    // code() is read by the tests only; the binary prints the line, not the code.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn code(&self) -> &'static str {
        match self {
            Error::Shared(error) | Error::Refs { error, .. } => error.code(),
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
    use std::{io, time::{Duration, UNIX_EPOCH}};

    #[test]
    fn codes_and_lines_are_stable() {
        let clock = || UNIX_EPOCH.duration_since(UNIX_EPOCH + Duration::from_secs(5)).unwrap_err();
        let parse = || serde_json::from_str::<u8>("x").unwrap_err();
        let cases = [
            (Shared::BadTarget { target: "x".into() }.into(), "E_BAD_TARGET", "pr-pick-rs: bad target x".to_string()),
            (
                Error::io("/p".as_ref(), io::Error::other("denied")),
                "E_IO",
                "pr-pick-rs: /p: denied".to_string(),
            ),
            (Shared::Clock { cause: clock() }.into(), "E_CLOCK", format!("pr-pick-rs: clock: {}", clock())),
            (
                Shared::NotObject { path: "/s".into(), detail: "d".into() }.into(),
                "E_STATE_NOT_OBJECT",
                "pr-pick-rs: /s is not a JSON object".to_string(),
            ),
            (Shared::NoHome.into(), "E_NO_HOME", "pr-pick-rs: HOME is not set or is empty".to_string()),
            (Error::Json { source: parse() }, "E_JSON", format!("pr-pick-rs: {}", parse())),
            (
                Shared::GhSpawn { target: "o".into(), cause: io::Error::other("missing") }.into(),
                "E_GH_SPAWN",
                "pr-pick-rs: gh failed for target o".to_string(),
            ),
            (
                Shared::GhExit { target: "o".into(), status: Default::default() }.into(),
                "E_GH",
                "pr-pick-rs: gh failed for target o".to_string(),
            ),
            (
                Error::Refs { repo: "o/r".into(), error: Shared::GhParse { target: "o/r".into(), line: 1, column: 1 } },
                "E_GH_PARSE",
                "pr-pick-rs: gh failed for repo o/r".to_string(),
            ),
            (
                Error::NotString { url: "/u".into() },
                "E_STATE_NOT_STRING",
                "pr-pick-rs: state of /u is not a string".to_string(),
            ),
            (
                Error::BadPass { entry: "reviewed:x".into() },
                "E_BAD_PASS",
                "pr-pick-rs: bad pass count in reviewed:x".to_string(),
            ),
        ];
        for (err, code, line) in cases {
            assert_eq!(err.code(), code);
            assert_eq!(err.to_string(), line);
            assert!(err.source().is_none_or(|c| !c.to_string().starts_with("cleanup-next-issue-getter:")));
        }
    }
}
