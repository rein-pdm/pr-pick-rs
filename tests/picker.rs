//! End-to-end picker tests: run the `pr-pick-rs` binary with a stub `gh` and a
//! stub `pr-state.sh`, in a temp folder that holds the state files.
#![cfg(unix)]

use serde_json::{json, Map, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime},
};

const P: &str = "https://github.com/o/r/pull";
const OLD: &str = "2000-01-01T00:00:00Z";

/// A stub gh: prints the rows of $STUB_URLS or $STUB_REFS, fails when $STUB_FAIL
/// is set, and records its arguments in $GH_ARGS.
const GH_STUB: &str = r#"#!/bin/sh
[ -z "${GH_ARGS:-}" ] || echo "$*" >> "$GH_ARGS"
[ -z "${STUB_FAIL:-}" ] || { [ "$STUB_FAIL" = silent ] || { echo "gh: first" >&2; echo "gh: second" >&2; }; exit 1; }
case "$*" in
  *baseRefName*) cat "$STUB_REFS";;
  *) cat "$STUB_URLS";;
esac
"#;

/// A stub pr-state.sh. $MODES_FILE lists "url mode" lines that make it fail:
/// exit (stderr, status 3), empty, json (invalid) or notask. Otherwise task "merge"
/// for each url listed in $READY_FILE, and "review" for the rest.
const PR_STATE_STUB: &str = r#"#!/bin/sh
echo "$1" >> "$CALLS_FILE"
mode=$(awk -v u="$1" '$1 == u { print $2 }' "$MODES_FILE")
case "$mode" in
  exit) printf 'line one\nline two\n' >&2; exit 3;;
  empty) exit 0;;
  json) echo '{"task":';;
  notask) echo '{"review":"x"}';;
  *) if grep -qxF "$1" "$READY_FILE"; then
       echo '{"task":"merge","review":"agent approved"}'
     else
       echo '{"task":"review","review":"no review"}'
     fi;;
esac
"#;

/// One temp folder per test. It is removed when the test ends.
struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("pr-pick-rs-test-{}-{n}", std::process::id()));
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("state")).unwrap();
        write_exec(&dir.join("bin/gh"), GH_STUB);
        write_exec(&dir.join("bin/pr-state.sh"), PR_STATE_STUB);
        Sandbox { dir }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn write_exec(path: &PathBuf, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The test inputs: the state, the candidate pull requests, the stack and the merge-ready set.
struct Fixture {
    state: Value,
    at: Value,
    urls: Vec<(String, String)>,
    ready: Vec<String>,
    refs: Vec<(String, String, String, bool)>,
    modes: Vec<(String, &'static str)>,
}

impl Fixture {
    /// `state` maps a pull request url to its state text, as the state file does.
    fn new(state: &[(String, &str)]) -> Self {
        Fixture { state: obj(state), at: json!({}), urls: vec![], ready: vec![], refs: vec![], modes: vec![] }
    }
    /// Make pr-state.sh fail for each url, with the stub's mode (see PR_STATE_STUB).
    fn modes(mut self, modes: Vec<(String, &'static str)>) -> Self {
        self.modes = modes;
        self
    }
    fn at(mut self, at: &[(String, &str)]) -> Self {
        self.at = obj(at);
        self
    }
    fn urls(mut self, urls: &[(String, &str)]) -> Self {
        self.urls = urls.iter().map(|(u, t)| (u.clone(), t.to_string())).collect();
        self
    }
    fn ready(mut self, ready: &[String]) -> Self {
        self.ready = ready.to_vec();
        self
    }
    /// A stack line: the pull request, its base branch, its head branch and whether its head is a fork.
    fn refs(mut self, refs: &[(String, &str, &str, bool)]) -> Self {
        self.refs = refs.iter().map(|(u, b, h, c)| (u.clone(), b.to_string(), h.to_string(), *c)).collect();
        self
    }
    /// Write the fixture into the sandbox's state folder and stub inputs.
    fn write(&self, sb: &Sandbox) {
        let day = today();
        let state = sb.dir.join("state");
        write_json(&state.join(format!("{day}.json")), &self.state);
        write_json(&state.join(format!("{day}.at.json")), &self.at);
        let urls: Vec<Value> = self
            .urls
            .iter()
            .map(|(u, t)| json!({"url": u, "updatedAt": t, "isDraft": false}))
            .collect();
        write_json(&sb.dir.join("urls.json"), &Value::Array(urls));
        let refs: Vec<Value> = self
            .refs
            .iter()
            .map(|(u, b, h, c)| json!({"url": u, "baseRefName": b, "headRefName": h, "isCrossRepository": c}))
            .collect();
        write_json(&sb.dir.join("refs.json"), &Value::Array(refs));
        fs::write(sb.dir.join("ready"), self.ready.iter().map(|u| format!("{u}\n")).collect::<String>()).unwrap();
        fs::write(sb.dir.join("modes"), self.modes.iter().map(|(u, m)| format!("{u} {m}\n")).collect::<String>()).unwrap();
    }
}

fn obj(pairs: &[(String, &str)]) -> Value {
    let map: Map<String, Value> = pairs.iter().map(|(k, v)| (k.clone(), Value::String(v.to_string()))).collect();
    Value::Object(map)
}

fn write_json(path: &PathBuf, value: &Value) {
    fs::write(path, value.to_string()).unwrap();
}

/// The UTC day that the picker uses for its state files.
fn today() -> String {
    let out = Command::new("date").args(["-u", "+%F"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Run the picker on `targets` with the sandbox's stubs.
fn run(sb: &Sandbox, targets: &[&str]) -> Output {
    run_with(sb, targets, |_| {})
}

/// Run the picker with the sandbox's stubs, after `edit` changed the command's environment.
fn run_with(sb: &Sandbox, targets: &[&str], edit: impl FnOnce(&mut Command)) -> Output {
    let path = format!("{}:{}", sb.dir.join("bin").display(), std::env::var("PATH").unwrap_or_default());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"));
    cmd.args(targets)
        .env("PATH", path)
        .env("REIN_PR_STATE_SH", sb.dir.join("bin/pr-state.sh"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("READY_FILE", sb.dir.join("ready"))
        .env("MODES_FILE", sb.dir.join("modes"))
        .env("CALLS_FILE", sb.dir.join("calls"))
        .env("GH_ARGS", sb.dir.join("gh_args"));
    edit(&mut cmd);
    cmd.output().unwrap()
}

/// Write the fixture, pick for owner `o`, and return the pick.
fn picked(fx: &Fixture) -> Value {
    let sb = Sandbox::new();
    fx.write(&sb);
    let out = run(&sb, &["o"]);
    assert!(out.status.success(), "picker failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn pick_json(pr: &str, pass: &str, retry: bool) -> Value {
    json!({"pr": pr, "pass": pass, "retry": retry, "none": false})
}

fn none_json() -> Value {
    json!({"pr": "-", "pass": "0", "retry": false, "none": true})
}

fn url(n: u32) -> String {
    format!("{P}/{n}")
}

/// A pull request with the default update time.
fn old(n: u32) -> (String, &'static str) {
    (url(n), OLD)
}

fn st(n: u32, text: &str) -> (String, &str) {
    (url(n), text)
}

/// Stack: 3 (base main) <- 2 (base b3) <- 1 (base b2). Parents go first.
fn stack() -> Vec<(String, &'static str, &'static str, bool)> {
    vec![
        (url(1), "b2", "b1", false),
        (url(2), "b3", "b2", false),
        (url(3), "main", "b3", false),
    ]
}

#[test]
fn reviewed_comes_first() {
    let fx = Fixture::new(&[st(1, "reviewed:1")]).urls(&[old(2), old(1)]);
    assert_eq!(picked(&fx), pick_json(&url(1), "2", false));
}

#[test]
fn new_comes_before_stuck() {
    let fx = Fixture::new(&[st(3, "started:1")]).urls(&[old(3), old(2)]);
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn stuck_is_picked_as_retry() {
    let fx = Fixture::new(&[st(3, "started:1")]).urls(&[old(3)]);
    assert_eq!(picked(&fx), pick_json(&url(3), "1", true));
}

#[test]
fn retry_state_is_never_picked() {
    let fx = Fixture::new(&[st(4, "retry:1")]).urls(&[old(4)]);
    assert_eq!(picked(&fx), none_json());
}

#[test]
fn new_is_picked_after_retry_is_skipped() {
    let fx = Fixture::new(&[st(4, "retry:1")]).urls(&[old(4), old(5)]);
    assert_eq!(picked(&fx), pick_json(&url(5), "1", false));
}

#[test]
fn all_handled_gives_none() {
    let fx = Fixture::new(&[st(6, "done"), st(7, "open"), st(8, "blocked")]).urls(&[old(6), old(7), old(8)]);
    assert_eq!(picked(&fx), none_json());
}

#[test]
fn reviewed_and_changed_comes_first() {
    let fx = Fixture::new(&[st(1, "reviewed:1")])
        .urls(&[old(2), (url(1), "2026-01-03T00:00:00Z")])
        .at(&[(url(1), "2026-01-02T00:00:00Z")]);
    assert_eq!(picked(&fx), pick_json(&url(1), "2", false));
}

#[test]
fn reviewed_unchanged_comes_after_new() {
    let fx = Fixture::new(&[st(1, "reviewed:1")])
        .urls(&[old(2), (url(1), "2026-01-01T00:00:00Z")])
        .at(&[(url(1), "2026-01-02T00:00:00Z")]);
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn reviewed_unchanged_comes_after_stuck() {
    let fx = Fixture::new(&[st(1, "reviewed:1"), st(3, "started:1")])
        .urls(&[(url(1), "2026-01-01T00:00:00Z"), old(3)])
        .at(&[(url(1), "2026-01-02T00:00:00Z")]);
    assert_eq!(picked(&fx), pick_json(&url(3), "1", true));
}

#[test]
fn reviewed_unchanged_is_the_last_resort() {
    let fx = Fixture::new(&[st(1, "reviewed:1")])
        .urls(&[(url(1), "2026-01-01T00:00:00Z")])
        .at(&[(url(1), "2026-01-02T00:00:00Z")]);
    assert_eq!(picked(&fx), pick_json(&url(1), "2", false));
}

#[test]
fn merge_ready_reviewed_comes_first() {
    let fx = Fixture::new(&[st(1, "reviewed:1"), st(3, "started:1")])
        .urls(&[old(2), (url(1), "2026-01-01T00:00:00Z"), old(3)])
        .at(&[(url(1), "2026-01-02T00:00:00Z")])
        .ready(&[url(1)]);
    assert_eq!(picked(&fx), pick_json(&url(1), "2", false));
}

#[test]
fn not_ready_reviewed_stays_last() {
    let fx = Fixture::new(&[st(1, "reviewed:1"), st(3, "started:1")])
        .urls(&[old(2), (url(1), "2026-01-01T00:00:00Z"), old(3)])
        .at(&[(url(1), "2026-01-02T00:00:00Z")]);
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn parent_comes_before_children() {
    let fx = Fixture::new(&[]).urls(&[old(1), old(2), old(3)]).refs(&stack());
    assert_eq!(picked(&fx), pick_json(&url(3), "1", false));
}

#[test]
fn depth_only_breaks_rank_ties() {
    let fx = Fixture::new(&[st(3, "started:1")]).urls(&[old(1), old(2), old(3)]).refs(&stack());
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn waiting_is_skipped_while_parent_is_open() {
    let fx = Fixture::new(&[st(2, "waiting:1"), st(3, "done")]).urls(&[old(2), old(3)]).refs(&stack());
    assert_eq!(picked(&fx), none_json());
}

#[test]
fn waiting_is_picked_once_parent_is_gone() {
    let fx = Fixture::new(&[st(2, "waiting:2"), st(3, "done")])
        .urls(&[old(2)])
        .refs(&[(url(2), "main", "b2", false)]);
    assert_eq!(picked(&fx), pick_json(&url(2), "2", false));
}

#[test]
fn fork_head_is_no_parent() {
    let fx = Fixture::new(&[st(1, "done"), st(2, "waiting:1")])
        .urls(&[old(1), old(2)])
        .refs(&[(url(1), "main", "main", true), (url(2), "main", "fix", false)]);
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn bad_target_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    for bad in ["version=v0.5.0", "https://gitlab.com/o/r/x", "a/b/c"] {
        let out = run(&sb, &[bad]);
        assert_eq!(out.status.code(), Some(1), "target {bad}");
        assert!(out.stdout.is_empty(), "target {bad} printed stdout");
    }
}

#[test]
fn gh_failure_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .arg("o")
        .env("PATH", format!("{}:{}", sb.dir.join("bin").display(), std::env::var("PATH").unwrap_or_default()))
        .env("STUB_FAIL", "1")
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn no_target_is_a_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs")).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn url_targets_become_owner_and_repo() {
    for target in ["https://github.com/o/r", "https://github.com/o/r/", "https://github.com/o/r.git"] {
        let sb = Sandbox::new();
        fx_empty().write(&sb);
        let args = sb.dir.join("gh_args");
        let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
            .arg(target)
            .env("PATH", format!("{}:{}", sb.dir.join("bin").display(), std::env::var("PATH").unwrap_or_default()))
            .env("GH_ARGS", &args)
            .env("STUB_URLS", sb.dir.join("urls.json"))
            .env("STUB_REFS", sb.dir.join("refs.json"))
            .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
            .output()
            .unwrap();
        assert!(out.status.success(), "target {target}");
        let gh_args = fs::read_to_string(&args).unwrap();
        assert!(gh_args.contains("-R o/r "), "target {target}: gh got {gh_args}");
    }
}

#[test]
fn merge_ready_check_is_cached_by_update_time() {
    let sb = Sandbox::new();
    let fx = Fixture::new(&[st(1, "reviewed:1")])
        .urls(&[(url(1), "2026-01-02T00:00:00Z")])
        .ready(&[url(1)]);
    fx.write(&sb);
    let first = run(&sb, &["o"]);
    assert!(first.status.success());
    let calls_after_first = fs::read_to_string(sb.dir.join("calls")).unwrap().lines().count();
    let second = run(&sb, &["o"]);
    assert!(second.status.success());
    let calls_after_second = fs::read_to_string(sb.dir.join("calls")).unwrap().lines().count();
    assert_eq!(calls_after_first, 1);
    assert_eq!(calls_after_second, calls_after_first);
}

fn fx_empty() -> Fixture {
    Fixture::new(&[])
}

#[test]
fn failed_pr_state_warns_and_caches_nothing() {
    let sb = Sandbox::new();
    let fx = Fixture::new(&[st(1, "reviewed:1"), st(2, "reviewed:1"), st(3, "reviewed:1"), st(4, "reviewed:1")])
        .urls(&[old(1), old(2), old(3), old(4)])
        .modes(vec![(url(1), "exit"), (url(2), "empty"), (url(3), "json"), (url(4), "notask")]);
    fx.write(&sb);
    let out = run(&sb, &["o"]);
    assert!(out.status.success(), "picker failed: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["pass"], "2");
    let stderr = String::from_utf8(out.stderr).unwrap();
    let warns: Vec<&str> = stderr.lines().collect();
    assert_eq!(warns.len(), 4, "stderr: {stderr}");
    for (line, want) in warns.iter().zip(["exit status", "empty output", "invalid JSON", "no string task"]) {
        assert!(line.starts_with("pr-pick-rs: warn: E_PR_STATE: "), "line: {line}");
        assert!(line.contains(want), "line: {line}");
        assert!(line.contains(P), "line: {line}");
    }
    assert!(warns[0].contains("line one line two"), "line: {}", warns[0]);
    let cache: Value = serde_json::from_str(&fs::read_to_string(sb.dir.join(format!("state/{}.ready.json", today()))).unwrap()).unwrap();
    assert_eq!(cache, json!({}));
}

#[test]
fn hundred_failed_pr_states_keep_gh_calls_fixed() {
    let sb = Sandbox::new();
    let urls: Vec<(String, &str)> = (1..=100).map(old).collect();
    let state: Vec<(String, &str)> = (1..=100).map(|n| st(n, "reviewed:1")).collect();
    let fx = Fixture::new(&state)
        .urls(&urls)
        .modes((1..=100).map(|n| (url(n), "exit")).collect());
    fx.write(&sb);
    let out = run(&sb, &["o"]);
    assert!(out.status.success(), "picker failed: {}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.lines().filter(|l| l.contains("warn: E_PR_STATE")).count(), 100);
    // One search for the owner, one pull request list for the repository.
    assert_eq!(fs::read_to_string(sb.dir.join("gh_args")).unwrap().lines().count(), 2);
}

#[test]
fn unreadable_run_file_fails_the_run() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    // A folder where the run file should be: it exists, but it cannot be read as text.
    fs::create_dir(sb.dir.join("state/run")).unwrap();
    let out = run(&sb, &["o"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("cannot use") && stderr.contains("state/run"), "stderr: {stderr}");
}

#[test]
fn future_run_file_time_counts_as_fresh() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let run_file = sb.dir.join("state/run");
    fs::write(&run_file, "2020-01-02\n").unwrap();
    let later = SystemTime::now() + Duration::from_secs(90 * 24 * 3600);
    fs::File::options().write(true).open(&run_file).unwrap().set_modified(later).unwrap();
    let out = run(&sb, &["o"]);
    assert!(out.status.success(), "picker failed: {}", String::from_utf8_lossy(&out.stderr));
    assert!(sb.dir.join("state/2020-01-02.json").exists(), "the run file day was not used");
}

#[test]
fn home_is_not_needed_when_no_pr_state_check_runs() {
    let sb = Sandbox::new();
    let fx = Fixture::new(&[]).urls(&[old(1)]);
    fx.write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env_remove("HOME").env_remove("REIN_PR_STATE_SH");
    });
    assert!(out.status.success(), "picker failed: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(), pick_json(&url(1), "1", false));
}

#[test]
fn missing_home_fails_when_default_pr_state_is_needed() {
    let sb = Sandbox::new();
    let fx = Fixture::new(&[st(1, "reviewed:1")]).urls(&[old(1)]);
    fx.write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env_remove("HOME").env_remove("REIN_PR_STATE_SH");
    });
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("HOME is not set"));
}

#[test]
fn empty_home_fails_when_default_state_folder_is_needed() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("HOME", "").env_remove("REIN_PROJECT_CLEANUP_STATE");
    });
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("HOME is not set"));
}

#[test]
fn gh_failure_keeps_its_stderr_on_one_line() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("STUB_FAIL", "1");
    });
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 1, "stderr: {stderr}");
    assert!(stderr.contains("gh failed for o"), "stderr: {stderr}");
    assert!(stderr.contains("gh: first gh: second"), "stderr: {stderr}");
}

#[test]
fn missing_gh_keeps_its_cause() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("PATH", sb.dir.join("no-such-dir"));
    });
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("cannot run gh for o"), "stderr: {stderr}");
}

#[test]
fn gh_invalid_json_keeps_its_cause() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::write(sb.dir.join("bad.json"), "[{oops").unwrap();
    let out = run_with(&sb, &["o"], |c| {
        c.env("STUB_URLS", sb.dir.join("bad.json"));
    });
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("gh printed invalid JSON for o"), "stderr: {stderr}");
}

#[test]
fn bad_state_file_names_the_file() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let state_file = sb.dir.join(format!("state/{}.json", today()));
    fs::write(&state_file, "{bad").unwrap();
    let out = run(&sb, &["o"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains(".json is not valid JSON"), "stderr: {stderr}");
    // The serde cause is kept: the message names the line and column.
    assert!(stderr.contains("line 1"), "stderr: {stderr}");

    fs::write(&state_file, "[1]").unwrap();
    let out = run(&sb, &["o"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains(".json is not a JSON object"), "stderr: {stderr}");
}

#[test]
fn gh_failure_names_the_target_and_the_next_step() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("STUB_FAIL", "silent");
    });
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("gh failed for o"), "stderr: {stderr}");
    assert!(stderr.contains("no output on stderr"), "stderr: {stderr}");
    assert!(stderr.contains("gh auth status"), "stderr: {stderr}");
}

#[test]
fn bad_state_entries_name_the_pull_request_and_the_state_file() {
    let day = today();
    let cases = [
        (json!(5), "is not a string"),
        (json!("reviewed:x"), "has a pass count that is not a number"),
    ];
    for (entry, want) in cases {
        let sb = Sandbox::new();
        let fx = Fixture::new(&[]).urls(&[old(1)]);
        fx.write(&sb);
        let state_file = sb.dir.join(format!("state/{day}.json"));
        fs::write(&state_file, json!({ url(1): entry }).to_string()).unwrap();
        let out = run(&sb, &["o"]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(&url(1)), "stderr: {stderr}");
        assert!(stderr.contains(&format!("{day}.json")), "stderr: {stderr}");
        assert!(stderr.contains(want), "stderr: {stderr}");
    }
}

/// Check that stderr is one report line: `pr-pick-rs: <level>: <code>: <message>`.
fn assert_report_line(stderr: &str, level: &str, code: &str) {
    let prefix = format!("pr-pick-rs: {level}: {code}: ");
    assert_eq!(stderr.lines().count(), 1, "stderr: {stderr}");
    assert!(stderr.starts_with(&prefix), "stderr: {stderr}");
    assert!(stderr.len() > prefix.len(), "stderr has no message: {stderr}");
}

#[test]
fn every_error_line_has_a_level_and_a_code() {
    // Bad target.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run(&sb, &["a/b/c"]);
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_BAD_TARGET");

    // No HOME, and no state folder set.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env_remove("HOME").env_remove("REIN_PROJECT_CLEANUP_STATE");
    });
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_NO_HOME");

    // A run file that cannot be read.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::create_dir(sb.dir.join("state/run")).unwrap();
    let out = run(&sb, &["o"]);
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_IO");

    // gh is missing.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("PATH", sb.dir.join("no-such-dir"));
    });
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_GH");

    // gh fails.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = run_with(&sb, &["o"], |c| {
        c.env("STUB_FAIL", "1");
    });
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_GH");

    // gh prints invalid JSON.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::write(sb.dir.join("bad.json"), "[{oops").unwrap();
    let out = run_with(&sb, &["o"], |c| {
        c.env("STUB_URLS", sb.dir.join("bad.json"));
    });
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_GH_PARSE");

    // A state file that is not an object.
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::write(sb.dir.join(format!("state/{}.json", today())), "[1]").unwrap();
    let out = run(&sb, &["o"]);
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_STATE_NOT_OBJECT");

    // A state entry that is not a string.
    let sb = Sandbox::new();
    Fixture::new(&[]).urls(&[old(1)]).write(&sb);
    fs::write(sb.dir.join(format!("state/{}.json", today())), json!({ url(1): 5 }).to_string()).unwrap();
    let out = run(&sb, &["o"]);
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_STATE_ENTRY");

    // pr-state.sh fails: a warning, and the picker still succeeds.
    let sb = Sandbox::new();
    Fixture::new(&[st(1, "reviewed:1")]).urls(&[old(1)]).modes(vec![(url(1), "exit")]).write(&sb);
    let out = run(&sb, &["o"]);
    assert!(out.status.success());
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "warn", "E_PR_STATE");
}

#[test]
fn non_utf8_argument_is_a_bad_target() {
    use std::os::unix::ffi::OsStrExt;
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .arg(std::ffi::OsStr::from_bytes(b"o\xff"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .output()
        .unwrap();
    // Exit 1 is the picker's error exit; a panic would exit 101.
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_report_line(&String::from_utf8(out.stderr).unwrap(), "error", "E_BAD_TARGET");
}
