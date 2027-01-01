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
/// is set (or, for the refs call only, when $STUB_FAIL_REFS is set), and records
/// its arguments in $GH_ARGS.
const GH_STUB: &str = r#"#!/bin/sh
[ -z "${GH_ARGS:-}" ] || echo "$*" >> "$GH_ARGS"
[ -z "${STUB_FAIL:-}" ] || exit 1
case "$*" in
  *baseRefName*) [ -z "${STUB_FAIL_REFS:-}" ] || exit 1; cat "$STUB_REFS";;
  *) cat "$STUB_URLS";;
esac
"#;

/// A stub pr-state.sh: task "merge" for each url listed in $READY_FILE.
const PR_STATE_STUB: &str = r#"#!/bin/sh
echo "$1" >> "$CALLS_FILE"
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
        }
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

/// Run the picker on `targets` with the sandbox's stubs, then the `extra` environment.
fn run_with(sb: &Sandbox, targets: &[&str], extra: &[(&str, &str)]) -> Output {
    let path = format!(
        "{}:{}",
        sb.dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Command::new(env!("CARGO_BIN_EXE_pr-pick-rs"))
        .args(targets)
        .env("PATH", path)
        .env("REIN_PR_STATE_SH", sb.dir.join("bin/pr-state.sh"))
        .env("REIN_PROJECT_CLEANUP_STATE", sb.dir.join("state"))
        .env("STUB_URLS", sb.dir.join("urls.json"))
        .env("STUB_REFS", sb.dir.join("refs.json"))
        .env("READY_FILE", sb.dir.join("ready"))
        .env("CALLS_FILE", sb.dir.join("calls"))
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
        "pr-pick-rs: gh output for {target} is not the expected pull request list JSON, update gh and run again (E_GH_PARSE): line 1 column 2"
    )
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
                "pr-pick-rs: bad target {bad:?}, use owner, owner/repo or a GitHub URL (E_BAD_TARGET)"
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
            "pr-pick-rs: state of {} is not a string, fix or remove its entry in today's state file (E_STATE_NOT_STRING)",
            url(1)
        ),
    );
}

#[test]
fn bad_pass_count_fails_with_no_stdout() {
    let sb = Sandbox::new();
    Fixture::new(&[st(1, "reviewed:x")])
        .urls(&[old(1)])
        .write(&sb);
    let out = run(&sb, &["o"]);
    assert_fails(
        &out,
        &format!(
            "pr-pick-rs: bad pass count in the state of {}, fix or remove its entry in today's state file (E_BAD_PASS): reviewed:x",
            url(1)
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
fn missing_home_fails_only_when_a_state_check_needs_it() {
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
        assert_fails(
            &out,
            "pr-pick-rs: HOME is not set or is empty, set HOME or REIN_PROJECT_CLEANUP_STATE (E_NO_HOME)",
        );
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

fn fx_empty() -> Fixture {
    Fixture::new(&[])
}
