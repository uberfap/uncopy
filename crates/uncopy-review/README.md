# uncopy-review (internal)

Toolkit-independent schema-1 evidence parser and review projection, plus bounded local FFmpeg preview helpers. Used by the legacy egui reviewer and the Tauri desktop backend. This crate is part of the repository workspace but is not published to crates.io. The CLI continues to stream the existing report format; this extraction does not migrate the writer or alter report semantics.

Run `cargo test --locked -p uncopy-review` for the shared parser tests. The GUI workflows exercise both consumers and the generated FFmpeg preview fixture.

The Linux workspace CI additionally generates two short identical videos, runs the actual CLI report exporter, and opens that output through the shared parser. The check requires two complete video records and nonempty matching/group evidence.
