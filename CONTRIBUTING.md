# Contributing to uncopy

Put matching and filesystem behavior in `crates/uncopy-core`. Keep argument
parsing, terminal output, and exit codes in `crates/uncopy-cli`.

Use a focused branch for a feature or fix. Add a regression test when changing
which files appear together. Small temporary files are sufficient for exact
matching tests because the scanner reads bytes without decoding media.

Run these checks from the workspace root with stable Rust before opening a PR.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Keep each commit buildable. In the pull request, describe the user-visible
change and how you checked it. For scanner bugs, include the operating system,
command, expected grouping, and a small example directory layout.
