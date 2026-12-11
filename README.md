# uncopy

Find exact duplicates in a local media library, even when someone has renamed a
file or moved it to another folder. Uncopy scans read-only and lists matching
paths together. You can use the command-line app on its own or embed the scanner
in a Rust application.

## Get started

With a current stable Rust toolchain installed, clone the repo and install the CLI.

```sh
git clone https://github.com/uberfap/uncopy.git
cd uncopy
cargo install --locked --path crates/uncopy-cli
uncopy scan ~/Videos ~/Downloads
```

To try it directly from the checkout, run
`cargo run --locked --bin uncopy -- scan ~/Videos`.

## Choose what to scan

| Command | What it checks |
| --- | --- |
| `uncopy scan ./Videos ./Music` | Common video, audio, and image extensions, recursively and case-insensitively |
| `uncopy scan --all-files ./Archive` | Every regular file, including extensionless files and sidecars |
| `uncopy scan ./clip.mp4 ./backup.bin` | The named files, regardless of extension |

A scan groups candidates by size, then streams matching-size files through BLAKE3.
Files must have identical lengths and content hashes to appear together. A
re-encode or a metadata edit changes the bytes and requires a different kind
of comparison. Perceptual matching and a desktop review app are planned.

For example, two matching files produce output like this:

```text
2 matching paths (4096 bytes each)
  "/media/backup/clip.mp4"
  "/media/video/clip.mp4"
```

On Unix, groups with hard links also show the number of distinct files. Several
paths can point to the same file, so multiplying path count by file size can
overstate the space you could recover. Overlapping scan roots count each path
once. Directory walks skip symbolic links encountered inside a root.

Results go to stdout. If a file or directory cannot be read, Uncopy reports the
path on stderr, keeps matches from the rest of the scan, and exits with status 1.
A completed scan exits with status 0, including when it finds duplicates.

## Compare audio across containers

```sh
uncopy compare-audio original.wav backup.flac
```

With FFmpeg on PATH, this command decodes the first audio track of each file
to 48 kHz mono 16-bit PCM and compares the sample hashes. Use it to compare
a lossless conversion or a remux. Downmixing discards channel differences.
A match applies only to the normalized audio. Video, additional tracks and
metadata can differ. Lossy re-encoding can change the samples. Both comparison
outcomes exit successfully. Missing tracks and decoding errors exit with status 1.

## Use the Rust crate

From another crate in this checkout, add a path dependency on
`crates/uncopy-core` (adjust the relative path for your manifest).

```rust
use uncopy_core::scan_exact;

let report = scan_exact(["./Videos", "./Downloads"]);
for group in report.groups {
    println!("{} matching paths, {} bytes each", group.paths.len(), group.size_bytes);
}
for issue in report.issues {
    eprintln!("{}: {}", issue.path.display(), issue.error);
}
```

For all extensions, call `uncopy_core::scan(roots, FileSelection::All)` with
`uncopy_core::FileSelection` in scope.

## Development and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for workspace checks and the contribution
workflow. Uncopy is licensed under the [MIT License](LICENSE).

The CLI and Rust crate share one version. See the [versioning policy](CONTRIBUTING.md#versioning)
for compatibility rules and release tags.
