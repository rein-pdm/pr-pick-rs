# pr-pick-rs

It prints the next open, non-draft pull request to handle for one or more GitHub
owners or repositories. It is the picker of the rein pr-pick program.

## Usage

```sh
pr-pick-rs fideslayer/web
pr-pick-rs tupe12334
```

It prints JSON with `pr`, `pass`, `retry` and `none`. Exit codes: `0` for a pick
(or none), `2` for no arguments, `1` for an error.

An error prints one line on stderr:

```text
pr-pick-rs: error: E_GH: gh failed for fideslayer/web (exit status: 1): <gh stderr>. Run `gh auth status`, then check the target
```

The level is `error` (the run stops) or `warn` (the pull request is skipped, and the
picker goes on). The code is one of `E_BAD_TARGET`, `E_NO_HOME`, `E_IO`, `E_CLOCK`,
`E_STATE_NOT_OBJECT`, `E_STATE_ENTRY`, `E_GH`, `E_GH_PARSE` and `E_PR_STATE`.
A `warn` line for `E_PR_STATE` means `pr-state.sh` failed for that pull request. Its
task is not cached, so the next run asks again.

It needs the GitHub CLI (`gh`) on `PATH`, and `bash` for the pr-handling
`pr-state.sh` script.

## State

- `REIN_PROJECT_CLEANUP_STATE`: state folder. Default `~/.config/rein/project-cleanup`.
- `REIN_PR_STATE_SH`: path to `pr-state.sh`. Default is the pr-handling install.

## Build and test

```sh
cargo build --release
cargo test
```

`tests/picker.rs` runs the binary against a stub `gh` and a stub `pr-state.sh`.
It covers the pick order, stacks, retries, bad targets, failed `gh` calls, the
error lines and the merge-ready cache.

## License

PolyForm Shield 1.0.0. See [LICENSE](LICENSE).
