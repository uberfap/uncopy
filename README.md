# uncopy

Uncopy is a Rust project for finding duplicate media and reviewing the
differences between copies. The Cargo workspace contains the reusable
`uncopy-core` crate and the `uncopy` command-line app.

## Find exact duplicates

```sh
cargo run --bin uncopy -- scan ~/Videos ~/Downloads
```

The scanner walks folders recursively, selects common video, audio, and
image extensions, and hashes files that share a byte size. Explicit file
arguments work with any extension. Results list matching paths, including
any hard links. Scans are read-only.

If a path cannot be read, Uncopy prints the error to stderr, reports any
matches it found, and exits with status 1.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```
