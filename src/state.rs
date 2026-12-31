use crate::error::Error;
use serde_json::{Map, Value};
use std::{
    env, fs, io,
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

/// The user's home folder. Only the default state paths need it.
pub fn home() -> Result<PathBuf, Error> {
    match env::var_os("HOME").filter(|h| !h.is_empty()) {
        Some(h) => Ok(PathBuf::from(h)),
        None => Err(Error::NoHome),
    }
}

/// Open the state files. The day comes from the run file while the run is active.
pub fn open() -> Result<Files, Error> {
    let dir = match env::var_os("REIN_PROJECT_CLEANUP_STATE").filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => home()?.join(".config/rein/project-cleanup"),
    };
    fs::create_dir_all(&dir).map_err(|source| io_err(&dir, source))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|source| Error::Clock { source })?
        .as_secs();
    let mut day = utc_day(now);
    // shortcut: a run with no record for 6 hours counts as over, upgrade when a pass can wait longer than that between records.
    let run = dir.join("run");
    if let Some(text) = recent_run(&run, Duration::from_secs(360 * 60))? {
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
            fs::write(path, "{}").map_err(|source| io_err(path, source))?;
        }
    }
    Ok(files)
}

/// The run file's text, when the file changed within `limit`. A missing run file is normal.
/// A run file time in the future counts as fresh.
fn recent_run(path: &Path, limit: Duration) -> Result<Option<String>, Error> {
    let modified = match fs::metadata(path) {
        Ok(meta) => meta.modified().map_err(|source| io_err(path, source))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_err(path, source)),
    };
    let fresh = modified.elapsed().map_or(true, |age| age < limit);
    if !fresh {
        return Ok(None);
    }
    fs::read_to_string(path)
        .map(Some)
        .map_err(|source| io_err(path, source))
}

fn io_err(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Read a state file. It must hold one JSON object.
pub fn read(path: &Path) -> Result<Json, Error> {
    let text = fs::read_to_string(path).map_err(|source| io_err(path, source))?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(Error::StateNotObject {
            path: path.to_path_buf(),
        }),
        Err(source) => Err(Error::StateParse {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Write a state file through a temporary file, so a crash never leaves half a file.
pub fn write(path: &Path, map: &Json) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(map).map_err(|source| Error::Encode {
        path: path.to_path_buf(),
        source,
    })?;
    fs::write(&tmp, text).map_err(|source| io_err(&tmp, source))?;
    fs::rename(&tmp, path).map_err(|source| io_err(path, source))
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
