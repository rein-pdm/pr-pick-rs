//! Every failure of a run. `code()` is stable; `Display` is the one stderr line.
use std::{fmt, io, path::PathBuf, time::SystemTimeError};

/// Which `gh` call failed: a target's pull request list, or a repo's refs.
#[derive(Debug)]
pub enum GhOf {
    Target(String),
    Repo(String),
}

impl fmt::Display for GhOf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GhOf::Target(t) => write!(f, "target {t}"),
            GhOf::Repo(r) => write!(f, "repo {r}"),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    BadTarget { target: String },
    Io { path: PathBuf, source: io::Error },
    Clock { source: SystemTimeError },
    NotObject { path: PathBuf },
    Json { source: serde_json::Error },
    Gh { of: GhOf },
    GhParse { of: GhOf, source: serde_json::Error },
    NotString { url: String },
    BadPass { entry: String },
}

impl Error {
    // code() is read by the tests only; the binary prints the line, not the code.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn code(&self) -> &'static str {
        match self {
            Error::BadTarget { .. } => "E_BAD_TARGET",
            Error::Io { .. } => "E_IO",
            Error::Clock { .. } => "E_CLOCK",
            Error::NotObject { .. } => "E_STATE_NOT_OBJECT",
            Error::Json { .. } => "E_JSON",
            Error::Gh { .. } => "E_GH",
            Error::GhParse { .. } => "E_GH_PARSE",
            Error::NotString { .. } => "E_STATE_NOT_STRING",
            Error::BadPass { .. } => "E_BAD_PASS",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadTarget { target } => write!(f, "pr-pick-rs: bad target {target}"),
            Error::Io { path, source } => write!(f, "pr-pick-rs: {}: {source}", path.display()),
            Error::Clock { source } => write!(f, "pr-pick-rs: clock: {source}"),
            Error::NotObject { path } => write!(f, "pr-pick-rs: {} is not a JSON object", path.display()),
            Error::Json { source } => write!(f, "pr-pick-rs: {source}"),
            Error::Gh { of } | Error::GhParse { of, .. } => write!(f, "pr-pick-rs: gh failed for {of}"),
            Error::NotString { url } => write!(f, "pr-pick-rs: state of {url} is not a string"),
            Error::BadPass { entry } => write!(f, "pr-pick-rs: bad pass count in {entry}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Clock { source } => Some(source),
            Error::Json { source } | Error::GhParse { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, GhOf};
    use std::{io, time::{Duration, UNIX_EPOCH}};

    #[test]
    fn codes_and_lines_are_stable() {
        let clock = || UNIX_EPOCH.duration_since(UNIX_EPOCH + Duration::from_secs(5)).unwrap_err();
        let parse = || serde_json::from_str::<u8>("x").unwrap_err();
        let cases = [
            (Error::BadTarget { target: "x".into() }, "E_BAD_TARGET", "pr-pick-rs: bad target x".to_string()),
            (
                Error::Io { path: "/p".into(), source: io::Error::other("denied") },
                "E_IO",
                "pr-pick-rs: /p: denied".to_string(),
            ),
            (Error::Clock { source: clock() }, "E_CLOCK", format!("pr-pick-rs: clock: {}", clock())),
            (
                Error::NotObject { path: "/s".into() },
                "E_STATE_NOT_OBJECT",
                "pr-pick-rs: /s is not a JSON object".to_string(),
            ),
            (Error::Json { source: parse() }, "E_JSON", format!("pr-pick-rs: {}", parse())),
            (
                Error::Gh { of: GhOf::Target("o".into()) },
                "E_GH",
                "pr-pick-rs: gh failed for target o".to_string(),
            ),
            (
                Error::GhParse { of: GhOf::Repo("o/r".into()), source: parse() },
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
        }
    }
}
