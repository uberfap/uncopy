# Desktop GUI direction

Status: proposed, not implemented.

The next milestone should include a local desktop evidence browser, rather
than building a second matching implementation. Keep the Rust core and CLI
as the source of matching semantics. Begin with a report-opening workflow:
a native file picker, pair/group browser, ranked alternatives, synchronized
left/right timeline previews, transform metadata, partial-decode warnings
and read-only navigation to source files. Never infer deletion safety from
a representative or an ambiguous group.

A reasonable implementation candidate is a Tauri desktop shell with a
Svelte/TypeScript frontend and a small Rust backend. Validate toolchain,
packaging and video codec support on Windows before committing to that
stack; Linux and macOS must be checked separately. Do not fetch media or
reports remotely by default. Keep native paths and arbitrary filenames
out of shell interpolation; JSON paths can be lossy, so avoid destructive
operations based on report paths. For large reports, parse/index locally
in the backend and paginate results rather than transferring the entire
report across the UI bridge.

Phase 1: open existing schema-1 evidence, browse groups and inspect clips.
Phase 2: start scans using the existing Rust API or a structured CLI
subprocess protocol, with progress, cooperative cancellation, partial
results and clear errors. Do not parse human-readable progress lines as
the long-term API.
Phase 3: explicit review decisions and exportable annotations; no automatic
deletion. Any future file operations require separate verification, explicit
confirmation, and recovery design.

GUI work should be a separate feature branch, with a reproducible build,
fixture-based UI tests and a Windows smoke test before publication.
