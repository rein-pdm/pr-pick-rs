//! End-to-end picker tests: run the `pr-pick-rs` binary with a stub `gh` and a
//! stub `pr-state.sh`, in a temp folder that holds the state files.
#![cfg(unix)]

use serde_json::{Map, Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

const P: &str = "https://github.com/o/r/pull";
const OLD: &str = "2000-01-01T00:00:00Z";

/// A stub gh: prints the rows of $STUB_URLS or $STUB_REFS, fails when $STUB_FAIL
/// is set (for the refs call only, $STUB_FAIL_REFS), fails with an stderr line for the
/// repository $STUB_FAIL_REPO, and records its arguments in $GH_ARGS. It logs its start
/// and end in $GH_EVENTS when set.
const GH_STUB: &str = r#"#!/bin/sh
[ -z "${GH_ARGS:-}" ] || echo "$*" >> "$GH_ARGS"
[ -z "${GH_EVENTS:-}" ] || { echo "start gh" >> "$GH_EVENTS"; sleep 0.05; echo "end gh" >> "$GH_EVENTS"; }
[ -z "${STUB_FAIL:-}" ] || exit 1
[ -z "${STUB_FAIL_REPO:-}" ] || case "$*" in *"-R $STUB_FAIL_REPO "*) echo "gh: no access to $STUB_FAIL_REPO" >&2; exit 1;; esac
case "$*" in
  *baseRefName*) [ -z "${STUB_FAIL_REFS:-}" ] || exit 1; cat "$STUB_REFS";;
  *) cat "$STUB_URLS";;
esac
"#;

/// A stub pr-state.sh: task "merge" for each url listed in $READY_FILE, and
/// failure for each url listed in $FAILED_FILE. It logs its start and end in $EVENTS_FILE.
const PR_STATE_STUB: &str = r#"#!/bin/sh
echo "$1" >> "$CALLS_FILE"
echo "start $1" >> "$EVENTS_FILE"
sleep 0.05
echo "end $1" >> "$EVENTS_FILE"
if grep -qxF "$1" "$FAILED_FILE"; then
  printf 'line one\nline two\n' >&2
  exit 1
fi
if grep -qxF "$1" "$READY_FILE"; then
  echo '{"task":"merge","review":"agent approved"}'
else
  echo '{"task":"review","review":"no review"}'
fi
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
    cache: Vec<(String, String, String)>,
    failed: Vec<String>,
}

impl Fixture {
    /// `state` maps a pull request url to its state text, as the state file does.
    fn new(state: &[(String, &str)]) -> Self {
        Fixture {
            state: obj(state),
            at: json!({}),
            urls: vec![],
            ready: vec![],
            refs: vec![],
            cache: vec![],
            failed: vec![],
        }
    }
    /// Ready-cache entries: the url, the update time it was checked at, and its task.
    fn cache(mut self, entries: &[(String, &str, &str)]) -> Self {
        self.cache = entries
            .iter()
            .map(|(u, t, k)| (u.clone(), t.to_string(), k.to_string()))
            .collect();
        self
    }
    /// Pull requests whose state check fails.
    fn failed(mut self, urls: &[String]) -> Self {
        self.failed = urls.to_vec();
        self
    }
    fn at(mut self, at: &[(String, &str)]) -> Self {
        self.at = obj(at);
        self
    }
    fn urls(mut self, urls: &[(String, &str)]) -> Self {
        self.urls = urls
            .iter()
            .map(|(u, t)| (u.clone(), t.to_string()))
            .collect();
        self
    }
    fn ready(mut self, ready: &[String]) -> Self {
        self.ready = ready.to_vec();
        self
    }
    /// A stack line: the pull request, its base branch, its head branch and whether its head is a fork.
    fn refs(mut self, refs: &[(String, &str, &str, bool)]) -> Self {
        self.refs = refs
            .iter()
            .map(|(u, b, h, c)| (u.clone(), b.to_string(), h.to_string(), *c))
            .collect();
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
        fs::write(
            sb.dir.join("ready"),
            self.ready
                .iter()
                .map(|u| format!("{u}\n"))
                .collect::<String>(),
        )
        .unwrap();
        fs::write(
            sb.dir.join("failed"),
            self.failed
                .iter()
                .map(|u| format!("{u}\n"))
                .collect::<String>(),
        )
        .unwrap();
        let cache: Map<String, Value> = self
            .cache
            .iter()
            .map(|(u, t, k)| (u.clone(), json!({"t": t, "task": k})))
            .collect();
        write_json(
            &state.join(format!("{day}.ready.json")),
            &Value::Object(cache),
        );
    }
}

fn obj(pairs: &[(String, &str)]) -> Value {
    let map: Map<String, Value> = pairs
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.to_string())))
        .collect();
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
    run_with(sb, targets, &[])
}

/// The picker on `targets` with the sandbox's stubs.
fn command(sb: &Sandbox, targets: &[&str]) -> Command {
    let path = format!(
        "{}:{}",
        sb.dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"));
    cmd.args(targets)
        .env("PATH", path)
        .env("REIN_PR_STATE_SH", sb.dir.join("bin/pr-state.sh"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("READY_FILE", sb.dir.join("ready"))
        .env("FAILED_FILE", sb.dir.join("failed"))
        .env("CALLS_FILE", sb.dir.join("calls"))
        .env("EVENTS_FILE", sb.dir.join("events"));
    cmd
}

/// Run the picker on `targets` with the sandbox's stubs, then the `extra` environment.
fn run_with(sb: &Sandbox, targets: &[&str], extra: &[(&str, &str)]) -> Output {
    command(sb, targets)
        .envs(extra.iter().copied())
        .output()
        .unwrap()
}

/// The run must exit 1, print nothing on stdout, and print exactly this stderr line.
fn assert_fails(out: &Output, line: &str) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "stdout was not empty");
    assert_eq!(String::from_utf8_lossy(&out.stderr), format!("{line}\n"));
}

/// The stderr of a `gh` call that exited 1 with no message: the library's block, then our line.
fn gh_exit_line(target: &str) -> String {
    format!(
        "gh messages for {target}:\ngh printed no message, run `gh auth status` and run again (E_GH)\npr-pick-rs: gh failed for {target}, see the gh message above (E_GH): exit status: 1"
    )
}

/// The line of `gh` output that is not JSON.
fn gh_parse_line(target: &str) -> String {
    format!(
        "pr-pick-rs: gh output for {target} is not the expected pull request list JSON, update gh and run again (E_GH_PARSE): invalid JSON syntax at line 1 column 2"
    )
}

fn read_lines(path: &PathBuf) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn read_json(path: &PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Write the fixture, pick for owner `o`, and return the pick.
fn picked(fx: &Fixture) -> Value {
    let sb = Sandbox::new();
    fx.write(&sb);
    let out = run(&sb, &["o"]);
    assert!(
        out.status.success(),
        "picker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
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
    let fx = Fixture::new(&[st(6, "done"), st(7, "open"), st(8, "blocked")]).urls(&[
        old(6),
        old(7),
        old(8),
    ]);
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
    let fx = Fixture::new(&[])
        .urls(&[old(1), old(2), old(3)])
        .refs(&stack());
    assert_eq!(picked(&fx), pick_json(&url(3), "1", false));
}

#[test]
fn depth_only_breaks_rank_ties() {
    let fx = Fixture::new(&[st(3, "started:1")])
        .urls(&[old(1), old(2), old(3)])
        .refs(&stack());
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn waiting_is_skipped_while_parent_is_open() {
    let fx = Fixture::new(&[st(2, "waiting:1"), st(3, "done")])
        .urls(&[old(2), old(3)])
        .refs(&stack());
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
        .refs(&[
            (url(1), "main", "main", true),
            (url(2), "main", "fix", false),
        ]);
    assert_eq!(picked(&fx), pick_json(&url(2), "1", false));
}

#[test]
fn bad_target_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    for bad in ["version=v0.5.0", "https://gitlab.com/o/r/x", "a/b/c"] {
        let out = run(&sb, &[bad]);
        assert_fails(
            &out,
            &format!(
                "pr-pick-rs: target {bad:?} is not an owner, owner/repo or GitHub URL, pass one of these forms (E_BAD_TARGET)"
            ),
        );
    }
}

#[test]
fn gh_failure_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .arg("o")
        .env(
            "PATH",
            format!(
                "{}:{}",
                sb.dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("STUB_FAIL", "1")
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .output()
        .unwrap();
    assert_fails(&out, &gh_exit_line("o"));
}

#[test]
fn gh_bad_json_target_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::write(sb.dir.join("urls.json"), "not json").unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(&out, &gh_parse_line("o"));
}

#[test]
fn gh_refs_failure_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().urls(&[old(1)]).write(&sb);
    let out = run_with(&sb, &["o"], &[("STUB_FAIL_REFS", "1")]);
    assert_fails(&out, &gh_exit_line("o/r"));
}

#[test]
fn gh_bad_json_repo_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().urls(&[old(1)]).write(&sb);
    fs::write(sb.dir.join("refs.json"), "not json").unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(&out, &gh_parse_line("o/r"));
}

#[test]
fn unusable_state_folder_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    fs::write(sb.dir.join("file"), "").unwrap();
    let state = sb.dir.join("file/state");
    let out = run_with(
        &sb,
        &["o"],
        &[("REIN_PROJECT_CLEANUP_STATE", state.to_str().unwrap())],
    );
    let cause = fs::create_dir_all(&state).unwrap_err();
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: could not use {}, fix the cause and run again (E_IO): {cause}",
            state.display()
        ),
    );
}

#[test]
fn state_that_is_not_an_object_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let path = sb.dir.join("state").join(format!("{}.json", today()));
    fs::write(&path, "[]").unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: {} is not a valid record of picks. Fix the file, or delete it (the data in it is lost) (E_STATE_NOT_OBJECT): expected a JSON object",
            path.display()
        ),
    );
}

#[test]
fn bad_ready_file_fails_with_its_own_line() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    let path = sb.dir.join("state").join(format!("{}.ready.json", today()));
    fs::write(&path, "[]").unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: {} is not a valid ready cache. Fix the file, or delete it (the data in it is lost) (E_STATE_NOT_OBJECT): expected a JSON object",
            path.display()
        ),
    );
}

#[test]
fn state_entry_that_is_not_a_string_fails_with_no_stdout() {
    let sb = Sandbox::new();
    fx_empty().urls(&[old(1)]).write(&sb);
    let path = sb.dir.join("state").join(format!("{}.json", today()));
    fs::write(&path, format!(r#"{{"{}": 5}}"#, url(1))).unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: state of {} in {} is not a string, fix or remove its entry in that file (E_STATE_NOT_STRING)",
            url(1),
            path.display()
        ),
    );
}

#[test]
fn bad_pass_count_fails_with_no_stdout() {
    let sb = Sandbox::new();
    Fixture::new(&[st(1, "reviewed:x")])
        .urls(&[old(1)])
        .write(&sb);
    let path = sb.dir.join("state").join(format!("{}.json", today()));
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: bad pass count in the state of {} in {}, fix or remove its entry in that file (E_BAD_PASS): reviewed:x: invalid digit found in string",
            url(1),
            path.display()
        ),
    );
}

#[test]
fn no_target_is_a_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty(), "stdout was not empty");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "pr-pick-rs: no target given, pass at least one owner or owner/repo (E_USAGE)\n"
    );
}

/// Run the picker on `o/r` from `cwd`, with each `(name, value)` set, or removed when the value is `None`.
fn run_bare(sb: &Sandbox, cwd: &PathBuf, env: &[(&str, Option<&str>)]) -> Output {
    let path = format!(
        "{}:{}",
        sb.dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"));
    cmd.arg("o/r")
        .current_dir(cwd)
        .env("PATH", path)
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("READY_FILE", sb.dir.join("ready"))
        .env("CALLS_FILE", sb.dir.join("calls"));
    for (name, value) in env {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
    cmd.output().unwrap()
}

#[test]
fn missing_home_with_no_state_folder_fails_and_writes_nothing() {
    for home in [None, Some("")] {
        let sb = Sandbox::new();
        fx_empty().write(&sb);
        let cwd = sb.dir.join("cwd");
        fs::create_dir(&cwd).unwrap();
        let env = [
            ("HOME", home),
            ("REIN_PROJECT_CLEANUP_STATE", None),
            ("REIN_PR_STATE_SH", None),
        ];
        let out = run_bare(&sb, &cwd, &env);
        assert_fails(
            &out,
            "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PROJECT_CLEANUP_STATE (E_NO_HOME)",
        );
        assert!(
            fs::read_dir(&cwd).unwrap().next().is_none(),
            "cwd was written, HOME {home:?}"
        );
    }
}

#[test]
fn missing_home_skips_the_state_check_and_names_the_variable() {
    for home in [None, Some("")] {
        let sb = Sandbox::new();
        Fixture::new(&[st(1, "reviewed:1")])
            .urls(&[old(1)])
            .write(&sb);
        let cwd = sb.dir.join("cwd");
        fs::create_dir(&cwd).unwrap();
        let state = sb.dir.join("state");
        let env = [
            ("HOME", home),
            ("REIN_PROJECT_CLEANUP_STATE", state.to_str()),
            ("REIN_PR_STATE_SH", None),
        ];
        let out = run_bare(&sb, &cwd, &env);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "stderr: {err}");
        assert_eq!(
            err,
            "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PR_STATE_SH, the merge-ready checks were skipped (E_NO_PR_STATE_HOME)\n"
        );
        let pick: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(pick, pick_json(&url(1), "2", false));
        assert!(
            !sb.dir.join("calls").exists(),
            "pr-state.sh ran, HOME {home:?}"
        );
        assert!(
            fs::read_dir(&cwd).unwrap().next().is_none(),
            "cwd was written, HOME {home:?}"
        );
    }
}

#[test]
fn missing_home_is_fine_when_no_state_check_is_needed() {
    let sb = Sandbox::new();
    Fixture::new(&[]).urls(&[old(1)]).write(&sb);
    let cwd = sb.dir.join("cwd");
    fs::create_dir(&cwd).unwrap();
    let state = sb.dir.join("state");
    let env = [
        ("HOME", None),
        ("REIN_PROJECT_CLEANUP_STATE", state.to_str()),
        ("REIN_PR_STATE_SH", None),
    ];
    let out = run_bare(&sb, &cwd, &env);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn failed_error_write_keeps_the_exit_code() {
    for (args, code) in [(vec![], 2), (vec!["a/b/c"], 1)] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
            .args(&args)
            .stderr(writer)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "args {args:?}");
    }
}

#[test]
fn closed_stdout_fails_without_panic() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    // The read end closes before the child starts, so its write always fails.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = command(&sb, &["o"]).stdout(writer).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.starts_with("pr-pick-rs: cannot write the result to stdout (E_WRITE_OUTPUT): "),
        "stderr: {stderr}"
    );
}

#[test]
fn thread_spawn_failure_fails_with_one_line() {
    let sb = Sandbox::new();
    fx_empty().write(&sb);
    // A stack this large cannot be reserved, so the first worker thread does not start.
    let out = run_with(&sb, &["o"], &[("RUST_MIN_STACK", "1000000000000000")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "stdout was not empty");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.lines().count(), 1, "stderr: {err}");
    assert!(
        err.starts_with("pr-pick-rs: could not start a thread, free system resources and run again (E_THREAD_SPAWN): "),
        "stderr: {err}"
    );
}

#[test]
fn url_targets_become_owner_and_repo() {
    for target in [
        "https://github.com/o/r",
        "https://github.com/o/r/",
        "https://github.com/o/r.git",
    ] {
        let sb = Sandbox::new();
        fx_empty().write(&sb);
        let args = sb.dir.join("gh_args");
        let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
            .arg(target)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    sb.dir.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("GH_ARGS", &args)
            .env("STUB_URLS", sb.dir.join("urls.json"))
            .env("STUB_REFS", sb.dir.join("refs.json"))
            .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
            .output()
            .unwrap();
        assert!(out.status.success(), "target {target}");
        let gh_args = fs::read_to_string(&args).unwrap();
        assert!(
            gh_args.contains("-R o/r "),
            "target {target}: gh got {gh_args}"
        );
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
    let calls_after_first = fs::read_to_string(sb.dir.join("calls"))
        .unwrap()
        .lines()
        .count();
    let second = run(&sb, &["o"]);
    assert!(second.status.success());
    let calls_after_second = fs::read_to_string(sb.dir.join("calls"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(calls_after_first, 1);
    assert_eq!(calls_after_second, calls_after_first);
}

#[test]
fn many_candidates_take_a_fixed_number_of_gh_calls() {
    let sb = Sandbox::new();
    let urls: Vec<(String, &str)> = (1..=150).map(old).collect();
    Fixture::new(&[]).urls(&urls).write(&sb);
    let args = sb.dir.join("gh_args");
    let out = run_with(&sb, &["o"], &[("GH_ARGS", args.to_str().unwrap())]);
    assert!(
        out.status.success(),
        "picker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // One search call for the candidates, one refs call for the repository.
    assert_eq!(fs::read_to_string(&args).unwrap().lines().count(), 2);
}

#[test]
fn many_checks_run_eight_at_a_time_with_the_same_result() {
    const UPDATED: &str = "2026-01-02T00:00:00Z";
    // 1-40: stale, ready. 41-80: stale, not ready. 81-100: stale, check fails.
    // 81-90 also have a stale "merge" entry, which must not count. 101-120: fresh cache.
    // 81-90 are listed twice, as overlapping targets list them. Failing checks come first.
    let state: Vec<(String, &str)> = (1..=120).map(|n| st(n, "reviewed:1")).collect();
    let urls: Vec<(String, &str)> = (81..=90)
        .chain(1..=120)
        .map(|n| (url(n), UPDATED))
        .collect();
    let stale_cache: Vec<(String, &str, &str)> =
        (81..=90).map(|n| (url(n), OLD, "merge")).collect();
    let fresh_cache: Vec<(String, &str, &str)> = (101..=120)
        .map(|n| (url(n), UPDATED, if n <= 110 { "merge" } else { "review" }))
        .collect();
    let fx = Fixture::new(&state)
        .urls(&urls)
        .ready(&(1..=40).map(url).collect::<Vec<_>>())
        .failed(&(81..=100).map(url).collect::<Vec<_>>())
        .cache(&[stale_cache, fresh_cache].concat());

    let sb = Sandbox::new();
    fx.write(&sb);
    let out = run(&sb, &["o"]);
    assert!(
        out.status.success(),
        "picker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pick: Value = serde_json::from_slice(&out.stdout).unwrap();
    // No checked entry is merge-ready yet, so the first fresh "merge" entry wins.
    assert_eq!(pick, pick_json(&url(101), "2", false));

    // One run makes exactly 8 checks, the first 8 stale URLs (all fail), and none for the fresh cache.
    let mut calls = read_lines(&sb.dir.join("calls"));
    calls.sort();
    let mut first: Vec<String> = (81..=88).map(url).collect();
    first.sort();
    assert_eq!(calls, first);

    // Checks overlap, and never more than 8 run at once.
    let peak = peak(&sb.dir.join("events"));
    assert!(peak > 1, "checks did not overlap");
    assert!(peak <= 8, "{peak} checks ran at once");

    // A second run checks the next 8: failed checks do not hold them back.
    fs::remove_file(sb.dir.join("calls")).unwrap();
    fs::remove_file(sb.dir.join("events")).unwrap();
    let out = run(&sb, &["o"]);
    assert!(
        out.status.success(),
        "picker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pick: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(pick, pick_json(&url(1), "2", false));
    let mut calls = read_lines(&sb.dir.join("calls"));
    calls.sort();
    let mut second: Vec<String> = (89..=90).chain(1..=6).map(url).collect();
    second.sort();
    assert_eq!(calls, second);

    // The cache holds the checked results, and the untouched entries.
    let mut expected = Map::new();
    for n in 1..=6 {
        expected.insert(url(n), json!({"t": UPDATED, "task": "merge"}));
    }
    for n in 81..=90 {
        expected.insert(url(n), json!({"t": UPDATED, "tries": 1}));
    }
    for n in 101..=120 {
        let task = if n <= 110 { "merge" } else { "review" };
        expected.insert(url(n), json!({"t": UPDATED, "task": task}));
    }
    let cache = sb.dir.join("state").join(format!("{}.ready.json", today()));
    assert_eq!(read_json(&cache), Value::Object(expected));
}

/// The most stub calls that ran at once, from their start and end lines.
fn peak(events: &PathBuf) -> usize {
    let (mut now, mut peak) = (0, 0);
    for line in read_lines(events) {
        match line.split_once(' ') {
            Some(("start", _)) => now += 1,
            Some(("end", _)) => now -= 1,
            _ => {}
        }
        peak = peak.max(now);
    }
    peak
}

#[test]
fn target_lists_run_eight_at_a_time() {
    let sb = Sandbox::new();
    Fixture::new(&[]).write(&sb);
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .args((1..=10).map(|i| format!("o/r{i}")))
        .env(
            "PATH",
            format!(
                "{}:{}",
                sb.dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("GH_EVENTS", sb.dir.join("events"))
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "picker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let peak = peak(&sb.dir.join("events"));
    assert!(peak > 1, "target lists did not overlap");
    assert!(peak <= 8, "{peak} target lists ran at once");
}

#[test]
fn failed_repository_reports_its_error_and_starts_no_later_chunk() {
    // Ten repositories: the sorted order puts o/r3 in the first chunk of eight, and o/r8 and o/r9 in the second.
    let urls: Vec<(String, &str)> = (1..=10)
        .map(|i| (format!("https://github.com/o/r{i}/pull/1"), OLD))
        .collect();
    let sb = Sandbox::new();
    Fixture::new(&[]).urls(&urls).write(&sb);
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .arg("o")
        .env(
            "PATH",
            format!(
                "{}:{}",
                sb.dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("STUB_FAIL_REPO", "o/r3")
        .env("GH_ARGS", sb.dir.join("gh_args"))
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("gh: no access to o/r3"), "stderr: {err}");
    assert!(
        err.contains("pr-pick-rs: gh failed for o/r3,"),
        "stderr: {err}"
    );
    let gh_args = fs::read_to_string(sb.dir.join("gh_args")).unwrap();
    assert!(
        !gh_args.contains("-R o/r8 ") && !gh_args.contains("-R o/r9 "),
        "a later chunk ran: {gh_args}"
    );
}

fn fx_empty() -> Fixture {
    Fixture::new(&[])
}

#[test]
fn failed_pr_state_is_reported_on_one_line() {
    let sb = Sandbox::new();
    Fixture::new(&[st(1, "reviewed:1")])
        .urls(&[old(1)])
        .failed(&[url(1)])
        .write(&sb);
    let out = run(&sb, &["o"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {err}");
    assert_eq!(err.lines().count(), 1, "stderr: {err}");
    assert!(
        err.contains(&url(1)) && err.contains("E_PR_STATE): exit status: 1: line one line two"),
        "stderr: {err}"
    );
}

#[test]
fn unusable_pr_state_output_is_reported() {
    for (body, want) in [
        ("true", "output is not JSON"),
        ("echo nope", "output is not JSON"),
        ("echo '{}'", "output has no task"),
    ] {
        let sb = Sandbox::new();
        write_exec(
            &sb.dir.join("bin/pr-state.sh"),
            &format!("#!/bin/sh\n{body}\n"),
        );
        Fixture::new(&[st(1, "reviewed:1")])
            .urls(&[old(1)])
            .write(&sb);
        let out = run(&sb, &["o"]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "stderr: {err}");
        assert!(err.contains(want), "{body}: {err}");
    }
}

#[test]
fn run_folder_fails_the_run() {
    let sb = Sandbox::new();
    Fixture::new(&[]).write(&sb);
    // A folder where the run file should be: the getter rejects it before any read.
    let run_file = sb.dir.join("state/run");
    fs::create_dir(&run_file).unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: {} is not a regular file, move it or delete it (E_NOT_FILE)",
            run_file.display()
        ),
    );
}

#[test]
fn run_file_day_outside_state_folder_fails_and_writes_nothing() {
    let sb = Sandbox::new();
    Fixture::new(&[]).write(&sb);
    let run_file = sb.dir.join("state/run");
    fs::write(&run_file, "../x\n").unwrap();
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: {} does not hold a YYYY-MM-DD day, fix the file or delete it (E_RUN_FILE_DAY)",
            run_file.display()
        ),
    );
    assert!(!sb.dir.join("x.json").exists());
}

#[test]
fn non_utf8_argument_is_a_bad_target() {
    use std::os::unix::ffi::OsStrExt;
    let out = Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .arg(std::ffi::OsStr::from_bytes(b"o\xff"))
        .output()
        .unwrap();
    // A panic would exit 101.
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("E_BAD_TARGET"));
}
