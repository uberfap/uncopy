# Publishing to crates.io

The public packages are `uncopy-core` (library) and `uncopy` (CLI).
The desktop, legacy GUI and shared `uncopy-review` library are private Cargo
packages. The directory
`crates/uncopy-cli` is retained; the executable and all commands are unchanged.

## Development and release checkpoints

Use a distinct prospective prerelease version on the development branch
when a coherent research batch is ready for validation. Keep the top
changelog entry marked `Unreleased` until the release candidate is
accepted. Update the root workspace version, its exact core dependency
pin, both GUI manifests and all three lockfiles together. Run:

```sh
python3 tools/check_release_version.py
```

The CI workflow checks this consistency; the release workflow additionally
requires a dated changelog entry and production ancestry. Publication waits
for workspace tests, crate packaging, native GUI and Tauri desktop checks,
and the dedicated spatial raster/encoded-media regression suite.
GitHub release notes are extracted from the matching changelog section. A version bump alone does not publish
anything. Review the exact candidate's Linux/Windows checks, crate
packaging, desktop compatibility, benchmark results, and known limitations
before merging. On main, use the existing `Release vX.Y.Z` commit or tag
mechanism only for the accepted version. Never reuse a published version.
Verify the GitHub release or prerelease, then publish the registry packages in
dependency order and confirm installation before changing install examples.

## Initial publication (completed)

Both packages were first published at 0.6.0-alpha.3 on 2026-12-12:
[uncopy-core](https://crates.io/crates/uncopy-core) and [uncopy](https://crates.io/crates/uncopy).
The following instructions record the initial process; do not repeat it for an
already published version.

1. Check that the names are available in the registry and that the GitHub
   release is published. Do not publish from an unreviewed development checkout.
2. Authenticate locally with `cargo login`. Never share a token in chat, logs,
   source code or a command-line argument.
3. In a clean checkout of the released tag, use the current stable toolchain:

```sh
cargo package -p uncopy-core -p uncopy --locked
cargo publish --locked -p uncopy-core --dry-run
cargo publish --locked -p uncopy-core
```

Wait for the core version to appear in the registry index. Then:

```sh
cargo publish --locked -p uncopy --dry-run
cargo publish --locked -p uncopy
```

Do not use `--no-verify` or `--allow-dirty` to bypass a packaging problem.
If an upload times out, check the registry before retrying. Do not republish a
version that already exists.

Verify a fresh installation with `cargo install --locked uncopy --version 0.6.0-alpha.3`.
The main README now links to the registry and API documentation.

## Subsequent releases: Trusted Publishing

After the first successful upload of **each** crate, open its settings on crates.io
and register a Trusted Publisher with:

- GitHub repository owner: `uberfap`
- Repository: `uncopy`
- Workflow filename: `crates-publish.yml`
- Environment: `crates-io`

Create the matching GitHub Actions environment and restrict its deployment
branches to main. Enable required reviewer protection where available.
Do not add a long-lived registry token to the repository.

The v0.6.6 release established that crates.io OIDC rejects the
`workflow_run` event (HTTP 400), even when the completed Release passed every
gate. The automatic continuation now separates event handling from credentials:

1. **Continue verified crates publication** (`crates-continue.yml`) listens
   for successful Release completions. Its read-only plan uses the workflow's
   trusted main checkout, never the triggering source, artifacts or caches.
   The plan validates the exact completed Release run and required jobs,
   production ancestry, version/tag, latest public stable release, and actual
   installer manifest/digest metadata. Skipped, failed, foreign, stale,
   prerelease and mismatched releases cannot advance.
2. A separate job with only `actions: write` dispatches the registered
   **Publish crates.io** workflow on main using the built-in `GITHUB_TOKEN`.
   GitHub explicitly supports triggering `workflow_dispatch` with that token
   ([documentation](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow)).
   The bridge has no registry environment, OIDC permissions, package upload
   steps or long-lived token. It sends the stable tag, exact tested commit,
   Release run ID, and attempt; it never chooses a substitute run.
3. The registered publisher accepts only `push` (the explicit request) and
   `workflow_dispatch`. Its automatic dispatch path revalidates the live
   Release, all jobs from that same attempt, the exact commit/tag and public
   assets independently, and requires the stable release still to be latest.
   It rechecks the same plan after the protected environment's approval.
   A stale or retried run cannot silently switch to a different attempt.

A manually pushed stable version tag is eligible only when the successful
Release reports it as its source. Every required job must belong to the same
run attempt; if a partial rerun is missing a required job, rerun the entire
Release workflow rather than bypassing the gate.

The bridge and publisher's event/permission separation and provenance
rechecks are covered by offline tests. The new automatic route's end-to-end
credential exchange must be verified on the next **intentional new stable
release**, not by dispatching or republishing v0.6.6 or another historical
tag. If the automatic dispatch cannot proceed, use the existing explicit
repository request below. Do not retry the unsupported `workflow_run`
credential exchange or bypass environment protection.

The publication job retains the registered workflow filename and protected
`crates-io` environment; it revalidates the plan after approval and checks
out the exact tested commit. It verifies packages before requesting short-lived
credentials, skips already indexed non-yanked versions, refuses yanked or
malformed registry evidence, and requires core to be indexed before CLI.
Fresh Linux and Windows registry smoke jobs run only after CLI availability.
The [explicit repository request](#explicit-repository-publication-requests)
remains a stable-release retry route.

Prereleases are not automatically uploaded to crates.io. For a prerelease or a
per-crate retry, use the manual **Publish crates.io** route on main with the
already published GitHub tag and `uncopy-core`, then `uncopy`. Both require
a successful Release for the exact tag commit; the CLI retry refuses to run
until the core version is indexed and not yanked. A successful CLI retry
also runs both fresh-install smoke jobs. The independent **Registry installation**
workflow remains available with its `version` input for registry verification.
Only after both fresh installs pass should the root README installation
example and docs.rs link be updated.

See the [Cargo publishing guide](https://doc.rust-lang.org/cargo/reference/publishing.html)
and [Trusted Publishing announcement](https://blog.rust-lang.org/2025/07/11/crates-io-development-update-2025-07/).

## Alpha.5 publication (completed)

Both `uncopy-core` and `uncopy` version 0.6.0-alpha.5 were published on
2026-12-13 using GitHub Actions Trusted Publishing, in dependency order.
The publication logs confirm registry availability for both packages.
Run Registry installation with version 0.6.0-alpha.5 to verify a fresh
installation independently of the packaging and publication checks.

## Alpha.6 release checkpoint

The experimental spatial research APIs and examples form the alpha.6
milestone. Persistent spatial storage and production library integration
are subsequent milestones rather than prerequisites for this research
prerelease. The existing CLI remains unchanged.

- [x] Prospective workspace, exact dependency pin, GUI versions and locks
      use 0.6.0-alpha.6.
- [x] Summarize the validated natural and generated experiments in the
      unreleased changelog, including misses and ambiguity.
- [x] Require the spatial research suite in the publication workflow.
- [x] Verify the exact candidate's full CI, including ordinary evidence
      parity against the immutable alpha.5 release commit.
- [x] Accept scope, date the changelog, and merge the reviewed candidate.
- [x] Verify the GitHub prerelease and tag from the release workflow.
- [x] Dispatch Trusted Publishing for core, then CLI; verify both versions
      and run the registry installation workflow.
- [x] Update published installation instructions after registry verification.
- [x] Start alpha.7 with synchronized prospective versions and an Unreleased
      changelog entry; preserve the alpha.6 tag.

The [release workflow](https://github.com/uberfap/uncopy/actions/runs/49130120774)
published the [alpha.6 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-alpha.6)
at `76d0887d1bdd643ba255618be88793da906448a5`. Trusted Publishing completed for
[core](https://github.com/uberfap/uncopy/actions/runs/49131065562) and then
[CLI](https://github.com/uberfap/uncopy/actions/runs/49131074857) on 2026-12-13.
[Fresh Linux and Windows installs](https://github.com/uberfap/uncopy/actions/runs/49131811317)
downloaded both alpha.6 packages and passed the version, help and exact-scan
checks. Development continues separately in [PR #39](https://github.com/uberfap/uncopy/pull/39).

## Alpha.7 release checkpoint

The [alpha.7 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-alpha.7)
was published on 2026-12-13 at `f56868dcd6ee779b116243a3f240ce3fddfb6ad3`.
All nine [release jobs](https://github.com/uberfap/uncopy/actions/runs/49136135884)
succeeded. Trusted Publishing completed for
[core](https://github.com/uberfap/uncopy/actions/runs/49137063223) and
[CLI](https://github.com/uberfap/uncopy/actions/runs/49137078510), in that order.
The [registry installation matrix](https://github.com/uberfap/uncopy/actions/runs/49137875051)
downloaded both alpha.7 crates on Linux and Windows and passed the installed
CLI version, help and exact-duplicate scan checks. The published installation
examples now use alpha.7. Experimental spatial storage and library retrieval
remain Rust APIs and repository examples, not production CLI defaults.

## Alpha.8 release checkpoint

The [alpha.8 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-alpha.8)
was published on 2026-12-13 at `d19dccca2b750a4739808c871a7b4d774851d83c`.
All nine [release jobs](https://github.com/uberfap/uncopy/actions/runs/49147083353)
passed. Trusted Publishing completed for [core](https://github.com/uberfap/uncopy/actions/runs/49150440047)
and then [CLI](https://github.com/uberfap/uncopy/actions/runs/49150458121).
The [registry installation matrix](https://github.com/uberfap/uncopy/actions/runs/49150644360)
downloaded both alpha.8 crates on Linux and Windows and passed the installed
CLI version, help and exact-duplicate scan checks. Public installation
examples now use alpha.8. Persistent spatial inventory, compact-only
preparation and bounded index reuse remain experimental Rust APIs and
repository research examples, not production CLI defaults.

## Final alpha and beta transition

The project owner has designated 0.6.0-alpha.9 as the final alpha. Do not
create alpha.10 or further alpha releases. After alpha.9 is published and
its fresh registry installation is confirmed, continue work on development
branches targeting 0.6.0-beta.1 (prospective version only). Publish beta
only after the readiness gates in [beta-readiness.md](beta-readiness.md)
are satisfied. Continue frequent focused commits and CI; a development
checkpoint does not require a published crate version.

## Alpha.9 release checkpoint — final alpha

The [alpha.9 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-alpha.9)
was published on 2026-12-13 at `f22ea9ba579471e66f27f65441a1d3b0c4d05590`.
All nine [release jobs](https://github.com/uberfap/uncopy/actions/runs/49154075754)
passed. Trusted Publishing completed for [core](https://github.com/uberfap/uncopy/actions/runs/49155480851)
and then [CLI](https://github.com/uberfap/uncopy/actions/runs/49155491731).
The [registry installation matrix](https://github.com/uberfap/uncopy/actions/runs/49155692000)
downloaded both alpha.9 crates on Linux and Windows and passed the installed
CLI version, help and exact-duplicate scan checks. Public installation
examples now use the final alpha. Experimental geometric and full-sequence
retrieval APIs are not production CLI defaults. Subsequent development is
prospective 0.6.0-beta.1; see [beta readiness](beta-readiness.md).

## Beta.1 release checkpoint

The [beta.1 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-beta.1)
was published at `a82d42c8dd68b3fc22d6553c4f286763a7acdaed`. All nine [release jobs](https://github.com/uberfap/uncopy/actions/runs/49175488919)
passed. Trusted Publishing completed for [core](https://github.com/uberfap/uncopy/actions/runs/49177172164)
and [CLI](https://github.com/uberfap/uncopy/actions/runs/49177182810), in order.
The [registry installation matrix](https://github.com/uberfap/uncopy/actions/runs/49177338274)
passed on Linux and Windows, including version, help and exact-duplicate scan checks.
Public installation examples now use beta.1. Desktop development continues
in draft [PR #48](https://github.com/uberfap/uncopy/pull/48); beta.2 is prospective only.

## Beta.2 release candidate

The complete desktop/distribution PR #48 passed all six checks on
`3b2a0328d97a1ccac6f1fb0bba6da67834982f0b` and was merged into main at
`f3a65a31afb5e0361e0318f40e04e7acad86ee71` with an identical tree. The release commit dates the
changelog and triggers the independent production release workflow.
The GitHub prerelease and Windows installer are not yet verified;
Trusted Publishing must follow in core/CLI dependency order, then fresh
registry installation verification. Public Cargo examples remain beta.1
until registry confirmation. #49 and #55 retain physical follow-up;
#51 tracks beta.3. No full-library rerun required.

## Beta.2 publication complete

The [v0.6.0-beta.2 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-beta.2) was published at `a9eb44ffea56d425a51139267f33a40a81c8052c`. All ten [production release jobs](https://github.com/uberfap/uncopy/actions/runs/49192871897) passed, including installed Windows worker verification and installer provenance. The public release contains `uncopy-windows-x64-setup.exe` and its SHA-256 manifest. Trusted Publishing passed for [core](https://github.com/uberfap/uncopy/actions/runs/49194493904) and [CLI](https://github.com/uberfap/uncopy/actions/runs/49194512653), in dependency order. [Fresh registry installation](https://github.com/uberfap/uncopy/actions/runs/49194661392) passed on Linux and Windows. Public version pins now use beta.2. The user confirmed the installed taskbar icon was corrected by refreshing the Windows icon cache; no binary hotfix is required. PR #56 adds installed-icon regression coverage separately. Remaining physical validation is tracked in #49/#55; beta.3 performance and reliability in #51.

## Beta.3 publication complete

The [v0.6.0-beta.3 prerelease](https://github.com/uberfap/uncopy/releases/tag/v0.6.0-beta.3) points to `5327af788c5cc48c29a04d7e1d6db578c6507afa`.
All ten [release jobs](https://github.com/uberfap/uncopy/actions/runs/49382577337) passed.
The public installer and manifest digests matched the verified Windows artifact.
Trusted Publishing completed for [uncopy-core](https://github.com/uberfap/uncopy/actions/runs/49385619861)
and then [uncopy](https://github.com/uberfap/uncopy/actions/runs/49385735944).
[Fresh installations](https://github.com/uberfap/uncopy/actions/runs/49385918993)
on Windows and Linux passed the version, help and duplicate-file checks.

PRs #102 and #103 integrated the decoder changes. PR #104 repaired the
documentation capture and stabilized the watchdog fixture. The
[1080p control results](https://github.com/uberfap/uncopy/issues/51#issuecomment-7711958441)
cover generated media. The owner's separate focused library matrix remains
pending. Keep the software defaults unchanged. macOS remains unverified.

## 0.6.0 stable release candidate

The owner has frozen the beta sequence after the beta.4 GitHub release.
Target 0.6.0 directly where possible; at most 0.6.0-rc.1 and 0.6.0-rc.2
may be published if final validation needs downloadable candidates.
No further beta or RC.3. Development commits and integration CI do not
create published versions. See [the stable scope freeze](beta-readiness.md)
for remaining acceptance gates. Keep the candidate changelog Unreleased
until acceptance. A downloadable RC can use the existing GitHub release
workflow and installer verification without requiring RC crate publication.
Do not advance public installation pins until both stable registry packages
and clean installation are independently verified.

## 0.6.0 stable publication complete

The [stable GitHub release](https://github.com/uberfap/uncopy/releases/tag/v0.6.0)
was published at `3c2aa54954639f3450a23e0a28396b4d0ea1d840` on 2026-12-17.
All seven pre-merge workflows and the [production release workflow](https://github.com/uberfap/uncopy/actions/runs/50132003970) passed.
Trusted Publishing passed for [core](https://github.com/uberfap/uncopy/actions/runs/50136702446)
and [CLI](https://github.com/uberfap/uncopy/actions/runs/50137015040), in order.
[Fresh registry installations](https://github.com/uberfap/uncopy/actions/runs/50137179437)
passed on Linux and Windows, including the version, help and exact-duplicate checks.
Public installation pins now use 0.6.0. Experimental hardware and matching paths
remain opt-in; macOS compatibility remains unverified.

## Explicit repository publication requests

1. Confirm the production **Release** run succeeded, the stable GitHub release
   is published (not draft or prerelease), and its tag resolves to the run's
   tested commit. Stop if those checks disagree.
2. Push an intentional commit to main changing `.github/crates-publish-request`
   to the released stable tag (`vX.Y.Z` only). This explicit route is a recovery
   option when the automatic continuation is ineligible or requires a retry.
   An ordinary development push does not authorize publication. Do not edit
   the tag.
3. Check **Publish crates.io** for the request commit. The job uses the existing
   `crates-io` environment and a short-lived credential. It verifies the tag
   and version, publishes core and waits for index availability before the CLI,
   skips already indexed non-yanked versions, and refuses yanked versions.
   Existing environment approval gates still apply.
4. Require the fresh registry installation and CLI smoke jobs to pass on
   Linux and Windows. If a job fails, inspect the registry and rerun the
   failed job on the original request rather than creating a different tag;
   use the manual per-crate route only if needed. Do not update public install
   instructions until both platforms pass.

[v0.6.1](https://github.com/uberfap/uncopy/releases/tag/v0.6.1) used this path:
[production Release](https://github.com/uberfap/uncopy/actions/runs/50140181361)
tested `2537cab9031c132f34dfa77f3e55c6491f72efc9`, then a separate request at
`d95262659c50e53e2ca3b53fab6446bb814df45a` drove
[ordered registry publication and both fresh-install jobs](https://github.com/uberfap/uncopy/actions/runs/50148130067).
The automatic continuation and its negative and retry controls are tracked in
[#121](https://github.com/uberfap/uncopy/issues/121). Run the offline planner
suite with `python3 -m unittest discover -s tools -p 'test_crates_publication.py'`.
These tests make no publication or credential requests. Do not test automatic publication by republishing a historical tag.


## 0.6.6 stable publication complete

The [v0.6.6 release](https://github.com/uberfap/uncopy/releases/tag/v0.6.6)
was published at `29e2ea34e2117555ac570ddbec0ac8ccba3e4947` on 2026-12-29.
All ten [production release jobs](https://github.com/uberfap/uncopy/actions/runs/52615822493)
passed, including installer provenance and actual packaged-worker verification.
The automatic registry continuation was rejected before uploading either crate
because its `workflow_run` event cannot obtain a crates.io Trusted Publishing token.
The explicit request at `9e8bde6c3f75387a31d04c557e049101475b4089` succeeded:
[ordered publication and fresh Linux/Windows registry installations](https://github.com/uberfap/uncopy/actions/runs/52620555435)
all passed. Public installation pins now use 0.6.6. No released tag was changed.
