//! Print the next open pull request to handle for rein pr-pick.

mod error;
mod github;
mod pick;
mod state;

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    thread,
};

/// Most `gh` and `pr-state.sh` calls that run at once. One run also checks at most this many stale pull requests.
const LIMIT: usize = 8;

#[derive(Serialize)]
struct Output {
    pr: String,
    pass: String,
    retry: bool,
    none: bool,
}

fn main() -> ExitCode {
    // A non-UTF-8 argument becomes a bad target; `env::args` panics on it.
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match run(&args).and_then(|out| {
        let text =
            serde_json::to_string_pretty(&out).map_err(|source| error::Error::Json { source })?;
        // `println!` panics on a closed stdout.
        writeln!(io::stdout(), "{text}").map_err(|source| error::Error::WriteOutput { source })
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr(), "{err}");
            ExitCode::from(
                if matches!(err, error::Error::Shared(error::Shared::Usage)) {
                    2
                } else {
                    1
                },
            )
        }
    }
}

fn run(args: &[String]) -> Result<Output, error::Error> {
    if args.is_empty() {
        return Err(error::Shared::Usage.into());
    }
    let targets = args
        .iter()
        .map(|a| cleanup_next_issue_getter::target::normalize(a))
        .collect::<Result<Vec<_>, _>>()?;
    let files = state::open()?;

    let lines = list_all(&targets, github::list_candidates)?;
    let repos: Vec<String> = github::repos_of(&lines).into_iter().collect();
    let refs = list_all(&repos, github::list_refs)?;

    let state_map = state::read(&files.state, "record of picks")?;
    let mut ready_map = state::read(&files.ready, "ready cache")?;
    let reviewed: Vec<&github::Candidate> = lines
        .iter()
        .filter(|c| {
            state_map
                .get(&c.url)
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("reviewed:"))
        })
        .collect();

    // One check per URL, even when two targets list it.
    let mut seen = HashSet::new();
    // shortcut: at most LIMIT checks per run, so a merge-ready pull request can wait for a later run; upgrade when runs must check all.
    let mut stale: Vec<&github::Candidate> = reviewed
        .iter()
        .copied()
        .filter(|c| fresh_task(&ready_map, c).is_none() && seen.insert(c.url.as_str()))
        .collect();
    // Failed checks go last, so they never hold back a pull request that was not tried.
    stale.sort_by_key(|c| tries(&ready_map, c));
    stale.truncate(LIMIT);
    if !stale.is_empty() {
        match pr_state_script() {
            Some(script) => {
                run_chunks(
                    &stale,
                    |c| pr_task(&script, &c.url),
                    |chunk, tasks| {
                        for (c, task) in chunk.iter().zip(tasks) {
                            // A failed check is reported and records the try; it never counts as merge-ready or stops the picker.
                            let entry = match task {
                                Ok(task) => serde_json::json!({"t": c.updated, "task": task}),
                                Err(err) => {
                                    let _ = writeln!(io::stderr(), "{err}");
                                    serde_json::json!({"t": c.updated, "tries": tries(&ready_map, c) + 1})
                                }
                            };
                            ready_map.insert(c.url.clone(), entry);
                        }
                        state::write(&files.ready, &ready_map)
                    },
                )?;
            }
            // No script to run: skip the checks. No check ran, so no try is recorded.
            None => {
                let _ = writeln!(io::stderr(), "{}", error::Error::NoPrStateHome);
            }
        }
    }

    let mut ready = HashSet::new();
    for c in &reviewed {
        if fresh_task(&ready_map, c).as_deref() == Some("merge") {
            ready.insert(c.url.clone());
        }
    }

    let at_map = state::read(&files.at, "record of seen update times")?;
    Ok(
        match pick::next(&lines, &state_map, &files.state, &at_map, &ready, &refs)? {
            Some(p) => Output {
                pr: p.pr,
                pass: p.pass,
                retry: p.retry,
                none: false,
            },
            None => Output {
                pr: "-".into(),
                pass: "0".into(),
                retry: false,
                none: true,
            },
        },
    )
}

/// The pr-handling `pr-state.sh` script that reports a pull request's task.
fn pr_state_script() -> Option<PathBuf> {
    if let Some(script) = env::var("REIN_PR_STATE_SH").ok().filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(script));
    }
    let dir = cleanup_next_issue_getter::state::home()
        .ok()?
        .join(".config/rein/programs/npm/node_modules/pr-handling");
    Some(
        fs::canonicalize(&dir)
            .unwrap_or(dir)
            .join("scripts/pr-state.sh"),
    )
}

/// Run `work` on each item, `LIMIT` at a time. `done` gets each chunk's results in input order; its error stops the run.
fn run_chunks<T: Sync, R: Send, E>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
    mut done: impl FnMut(&[T], Vec<R>) -> Result<(), E>,
) -> Result<(), E> {
    let work = &work;
    for chunk in items.chunks(LIMIT) {
        let results = thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|item| s.spawn(move || work(item)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("worker thread panicked"))
                .collect::<Vec<R>>()
        });
        done(chunk, results)?;
    }
    Ok(())
}

/// Run one `gh` list per name, in parallel. Rows keep the order of the names.
fn list_all<T: Send>(
    names: &[String],
    list: impl Fn(&str) -> Result<Vec<T>, error::Error> + Sync,
) -> Result<Vec<T>, error::Error> {
    let mut all = Vec::new();
    run_chunks(
        names,
        |name| list(name),
        |_, results| -> Result<(), error::Error> {
            for rows in results {
                all.extend(rows?);
            }
            Ok(())
        },
    )?;
    Ok(all)
}

/// The task that the cache holds for this pull request, when its entry is for the current update time.
fn fresh_task(ready_map: &state::Json, c: &github::Candidate) -> Option<String> {
    ready_map
        .get(&c.url)
        .filter(|e| e.get("t").and_then(Value::as_str) == Some(c.updated.as_str()))
        .and_then(|e| e.get("task"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// How many checks of this pull request failed since its last good one.
fn tries(ready_map: &state::Json, c: &github::Candidate) -> u64 {
    ready_map
        .get(&c.url)
        .and_then(|e| e.get("tries"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// Run `pr-state.sh` for one pull request and return its `task`.
fn pr_task(script: &Path, url: &str) -> Result<String, error::Error> {
    let fail = |detail: String| error::Error::PrState {
        url: url.to_string(),
        detail,
    };
    let out = Command::new("bash")
        .arg(script)
        .arg(url)
        .output()
        .map_err(|e| fail(format!("could not run bash: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
        return Err(fail(format!("{}: {stderr}", out.status)));
    }
    let parsed: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| fail(format!("output is not JSON: {e}")))?;
    match parsed.get("task").and_then(Value::as_str) {
        Some(task) if !task.is_empty() => Ok(task.to_string()),
        _ => Err(fail("output has no task".into())),
    }
}
