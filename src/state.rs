use crate::error::{Error, Shared};
use serde_json::{Map, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub type Json = Map<String, Value>;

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
    fs::create_dir_all(&dir).map_err(|source| Error::io(dir.clone(), source))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|source| Shared::Clock { source })?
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
            fs::write(path, "{}").map_err(|source| Error::io(path.to_path_buf(), source))?;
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
    let text = fs::read_to_string(path).map_err(|source| Error::io(path.to_path_buf(), source))?;
    let not_object = |detail: String| Shared::NotObject { path: path.display().to_string(), detail }.into();
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(not_object("expected a JSON object".to_string())),
        Err(e) => Err(not_object(format!("line {} column {}", e.line(), e.column()))),
    }
}

/// Write a state file through a temporary file, so a crash never leaves half a file.
pub fn write(path: &Path, map: &Json) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(map).map_err(|source| Error::Json { source })?;
    fs::write(&tmp, text).map_err(|source| Error::io(tmp.clone(), source))?;
    fs::rename(&tmp, path).map_err(|source| Error::io(path.to_path_buf(), source))
}

/// The UTC calendar day of a Unix time, as `YYYY-MM-DD`.
pub fn utc_day(unix_secs: u64) -> String {
    // Howard Hinnant's civil-from-days algorithm.
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::utc_day;

    #[test]
    fn formats_utc_days() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(1_767_139_200), "2025-12-31");
    }
}
