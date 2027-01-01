# pr-pick-rs

It prints the next open, non-draft pull request to handle for one or more GitHub
owners or repositories. It is the picker of the rein pr-pick program.

## Usage

```sh
pr-pick-rs fideslayer/web
pr-pick-rs tupe12334
```

It prints JSON with `pr`, `pass`, `retry` and `none`. Exit codes: `2` for no
arguments, `1` for a bad target, a failed `gh` call, a failed write to stdout, a
thread that could not start (`E_THREAD_SPAWN`) or a panicked worker thread
(`E_WORKER_PANIC`).

It needs the GitHub CLI (`gh`) on `PATH`, and `bash` for the pr-handling
`pr-state.sh` script. A failed `pr-state.sh` check prints one line on stderr and
the run continues.

## State

- `REIN_PROJECT_CLEANUP_STATE`: state folder. Default `~/.config/rein/project-cleanup`.
- `REIN_PR_STATE_SH`: path to `pr-state.sh`. Default is the pr-handling install.

## Build and test

```sh
cargo build --release
cargo test
```

`tests/picker.rs` runs the binary against a stub `gh` and a stub `pr-state.sh`.
It covers the pick order, stacks, retries, bad targets, failed `gh` calls and the
merge-ready cache.

## License

PolyForm Shield 1.0.0. See [LICENSE](LICENSE).
