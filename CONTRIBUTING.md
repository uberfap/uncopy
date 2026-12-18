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

For changes to video matching, also run the generated-media regression
suite with FFmpeg and ffprobe installed:

```sh
cargo test --locked -p uncopy --test excerpts -- --ignored --nocapture
```

These tests are explicitly ignored in the default suite because they require
external media tools. Running the command above fails if either is missing.
Fixtures are generated in a temporary directory, not checked into Git.

Keep each commit buildable. In the pull request, describe the user-visible
change and how you checked it. For scanner bugs, include the operating system,
command, expected grouping, and a small example directory layout.

## Versioning

The CLI and core crate ship together. Both inherit `workspace.package.version`
from the root Cargo.toml, and `uncopy --version` uses that same value. The
initial release target was **0.1.0**, covering the read-only exact-match scanner.
Git tags identify releases. Use a commit SHA to identify a development build.

Prefer small, independently useful releases over accumulating unrelated features.
Choose one version bump per release, based on the largest change since the
previous tag. A compatible fix can ship as its own patch; a new user-facing
capability can ship as its own minor. Do not bump versions for every internal
commit. For an incomplete but validated capability, publish a prerelease
(e.g. 0.4.0-alpha.1, then 0.4.0-alpha.2) before the final stable version.
A development branch version is not a published release. The compatibility contract covers the public Rust API, CLI
commands and flags, exit codes, and any documented machine-readable formats.

| Change | Before 1.0 | From 1.0 onward |
| --- | --- | --- |
| Compatible fix, such as correcting duplicate counts | Patch | Patch |
| New capability, such as an optional scan mode | Minor | Minor |
| Incompatible change, such as removing a flag or changing a public return type | Minor, with migration notes | Major, with migration notes |

Routine documentation, tests, and refactoring can ride with the next release.
For a planned preview, append a prerelease suffix such as `0.4.0-alpha.1`.
Choose 1.0.0 when the project is ready to support the documented interfaces
across the 1.x series.

### Cutting a release

1. Review the changes since the last tag and choose the version. For the first
   release, review the history from the initial commit.
2. Synchronize the workspace version, the exact version in `workspace.dependencies.uncopy-core`,
   the desktop and legacy GUI manifests, and their lockfiles. Run `cargo check --workspace`
   to refresh Cargo.lock and commit manifest and lockfile changes together. Update CHANGELOG.md
   when cutting a release. Update public registry installation examples only after verifying fresh
   installs of the published version.
3. Run the workspace checks above and confirm `cargo run --locked --bin uncopy
   -- --version` prints the intended version.
4. Include any migration steps in the merged PR description so they appear
   with the changes linked by the generated release notes.
5. Push a release commit on main with the exact subject `Release vX.Y.Z`.
   The workflow checks the version, tests the release commit on Linux and Windows, then creates an annotated tag and publishes generated notes.
   A manually pushed version tag also runs release validation. Prerelease
   tags produce prereleases. Published tags are immutable.

For crates.io packages, follow [the publication guide](docs/publishing.md).
The public CLI package is named `uncopy`; its source remains in `crates/uncopy-cli`.
The desktop and legacy GUI packages are not published to crates.io.

### Platform validation

Linux and Windows are required for merges and release publication. The macOS
runner has repeatedly remained queued without executing checks. macOS is now
an independent, manually triggered compatibility workflow; a missing run is
not a pass. Do not claim macOS support is validated unless that workflow has
actually succeeded for the relevant commit. Restore a required macOS gate
when reliable runner capacity is available.
