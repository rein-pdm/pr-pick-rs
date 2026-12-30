# pr-pick-rs

Rust port of the rein pr-pick `next-pr.sh` script. It prints the next open,
non-draft pull request to handle for one or more GitHub owners or repositories.

## Usage

```sh
pr-pick-rs fideslayer/web
pr-pick-rs tupe12334
```

It prints JSON with `pr`, `pass`, `retry` and `none`. Exit codes: `2` for no
arguments, `1` for a bad target or a failed `gh` call.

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

## License

PolyForm Shield 1.0.0. See [LICENSE](LICENSE).
