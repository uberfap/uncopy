#!/usr/bin/env python3
"""Fail-closed publication planning for the registered crates-publish workflow.

The planner runs on the production workflow checkout (not the release tag) before
the job can enter the crates-io environment. It never requests an OIDC token.
The same plan is computed again after approval, before checking out the source.
"""
import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import tomllib

REPO = "uberfap/uncopy"
RELEASE_PATH = ".github/workflows/release.yml"
REQUEST_PATH = ".github/crates-publish-request"
PACKAGES = ("uncopy-core", "uncopy")
VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
TAG_RE = re.compile(r"v" + VERSION + r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")
SHA_RE = re.compile(r"[0-9a-f]{40}")
STABLE_JOBS = {
    "version",
    "checks / check (ubuntu-latest)",
    "checks / check (windows-latest)",
    "packaging / package",
    "native-gui / gui (ubuntu-latest)",
    "native-gui / gui (windows-latest)",
    "desktop / windows",
    "spatial / raster",
    "installer / installer",
    "publish",
}


class GateError(ValueError):
    """The available evidence does not authorize publication."""


def require(condition, reason):
    if not condition:
        raise GateError(reason)


def validate_tag(tag, *, stable=False):
    require(isinstance(tag, str) and TAG_RE.fullmatch(tag), "invalid release tag")
    require(not stable or "-" not in tag, "automatic requests require stable tags")
    return tag


def validate_sha(sha):
    require(isinstance(sha, str) and SHA_RE.fullmatch(sha), "invalid commit SHA")
    return sha


def positive_integer(value, label):
    require(type(value) is int and value > 0, f"invalid {label}")
    return value


def dispatch_integer(value, label):
    """workflow_dispatch inputs are strings; reject coercions and injection."""
    require(isinstance(value, str) and re.fullmatch(r"[1-9][0-9]{0,18}", value),
            f"invalid {label}")
    return int(value)


def valid_repo(repo):
    return isinstance(repo, dict) and repo.get("full_name") == REPO


def validate_run(run, sha, tag):
    """The run must be the same-repository Release push for this exact source."""
    require(run.get("name") == "Release" and run.get("path") == RELEASE_PATH,
            "wrong workflow identity")
    require(run.get("event") == "push" and run.get("status") == "completed"
            and run.get("conclusion") == "success", "Release did not succeed")
    require(valid_repo(run.get("repository")) and valid_repo(run.get("head_repository")),
            "Release has a foreign source repository")
    require(run["repository"].get("id") == run["head_repository"].get("id")
            and type(run["repository"].get("id")) is int,
            "Release repository IDs do not agree")
    require(run.get("head_sha") == sha and run.get("head_branch") in ("main", tag),
            "Release source differs from the exact production commit/tag")
    positive_integer(run.get("id"), "Release run ID")
    positive_integer(run.get("run_attempt"), "Release attempt")


def validate_jobs(jobs, run, tag):
    """A skipped Release workflow can be green; require the actual jobs and steps."""
    names = [job.get("name") for job in jobs]
    required = STABLE_JOBS if "-" not in tag else {"version", "publish"}
    require(required.issubset(names) and len(names) == len(set(names)),
            "incomplete or ambiguous Release jobs")
    for job in jobs:
        require(job.get("run_id") == run["id"] and job.get("head_sha") == run["head_sha"]
                and type(job.get("run_attempt")) is int and job["run_attempt"] == run["run_attempt"]
                and job.get("status") == "completed" and job.get("conclusion") == "success",
                "a Release job did not succeed on the selected commit")
    # The stable workflow's actual version/tag gates and publication step must run.
    if "-" not in tag:
        expected_steps = {
            "version": {"Require release commit on production history",
                        "Validate release metadata and dated changelog",
                        "Verify the tag matches the workspace version"},
            "publish": {"Validate installer provenance", "Tag the tested release commit",
                        "Publish GitHub release"},
        }
        for job in jobs:
            required_steps = expected_steps.get(job["name"], set())
            succeeded = {s.get("name") for s in job.get("steps", [])
                         if s.get("status") == "completed" and s.get("conclusion") == "success"}
            require(required_steps.issubset(succeeded), "a required Release step was skipped")


def validate_release(release, tag):
    require(release.get("tag_name") == tag and release.get("draft") is False
            and release.get("prerelease") is ("-" in tag),
            "GitHub release is missing, draft, or has different release classification")


def validate_manifest(release, manifest_bytes, sha, tag):
    """Match the public stable installer to the manifest and tested commit.

    The Release workflow already hashes the actual installer; compare its uploaded
    asset digest with the public manifest, without downloading the executable again.
    """
    assets = release.get("assets", [])
    manifests = [a for a in assets if a.get("name") == "package-manifest.json"]
    installers = [a for a in assets if a.get("name") == "uncopy-windows-x64-setup.exe"]
    require(len(manifests) == len(installers) == 1, "stable release assets are missing")
    manifest, installer = manifests[0], installers[0]
    require(manifest.get("state") == installer.get("state") == "uploaded",
            "release assets are not uploaded")
    require(manifest.get("digest") == "sha256:" + hashlib.sha256(manifest_bytes).hexdigest(),
            "public manifest digest mismatch")
    data = json.loads(manifest_bytes)
    require(data.get("schema") == 1 and data.get("commit") == sha
            and data.get("version") == tag[1:] and data.get("host") == "x86_64-pc-windows-msvc"
            and data.get("installer_name") == installer.get("name"),
            "public installer manifest does not describe the tested source")
    digest = data.get("installer_sha256")
    require(isinstance(digest, str) and re.fullmatch(r"[a-f0-9]{64}", digest)
            and installer.get("digest") == "sha256:" + digest,
            "public installer digest differs from release manifest")


@dataclass(frozen=True)
class Plan:
    tag: str
    sha: str
    run_id: int
    run_attempt: int
    core: bool
    cli: bool

    def outputs(self):
        return {
            "publish": "true", "tag": self.tag, "version": self.tag[1:],
            "sha": self.sha, "run_id": str(self.run_id), "run_attempt": str(self.run_attempt),
            "core": str(self.core).lower(), "cli": str(self.cli).lower(),
        }


def verify_selected_run(state, run, sha, tag, observed=None):
    validate_run(run, sha, tag)
    if observed is not None:
        validate_run(observed, sha, tag)
        keys = ("id", "run_attempt", "workflow_id", "head_sha", "head_branch")
        require(all(run.get(k) == observed.get(k) for k in keys), "stale Release completion")
    require(run.get("workflow_id") == state.workflow_id(), "wrong registered Release workflow ID")
    if run["head_branch"] == "main":
        require(state.subject(sha) == "Release " + tag, "not an intentional Release commit")
    validate_jobs(state.jobs(run["id"], run["run_attempt"]), run, tag)
    # Reject a delayed completion if the run has since been retried.
    latest = state.run(run["id"])
    validate_run(latest, sha, tag)
    require(all(latest.get(k) == run.get(k) for k in ("id", "run_attempt", "workflow_id", "head_sha", "head_branch")),
            "Release attempt changed during validation")


def find_successful_run(state, sha, tag):
    for candidate in state.runs(sha):
        live = state.run(positive_integer(candidate.get("id"), "Release run ID"))
        try:
            verify_selected_run(state, live, sha, tag)
        except GateError:
            continue
        return live
    raise GateError("no successful, complete production Release for the exact tag commit")


def plan_publication(event_name, event, context_sha, context_ref, repository, state):
    require(repository == REPO and valid_repo(event.get("repository"))
            and context_ref == "refs/heads/main", "publication must run from production main")
    validate_sha(context_sha)
    state.refresh()
    continuation = None
    if event_name == "workflow_run":
        observed = event.get("workflow_run") or {}
        # A normal main push can produce an all-skipped Release. This is not a request.
        if (event.get("action") != "completed" or observed.get("conclusion") != "success"
                or observed.get("event") != "push"):
            return None
        sha = validate_sha(observed.get("head_sha"))
        require(state.is_ancestor(sha), "Release commit is not on current production history")
        tag = validate_tag("v" + state.version(sha))
        if observed.get("head_branch") == "main" and state.subject(sha) != "Release " + tag:
            return None
        if "-" in tag:
            return None  # RC/preview GitHub releases remain independent of crates.io.
        run = state.run(positive_integer(observed.get("id"), "Release run ID"))
        verify_selected_run(state, run, sha, tag, observed)
        require(state.resolve_tag(tag) == sha, "tag no longer identifies Release's tested commit")
        require(state.latest_release_tag() == tag, "stale stable Release; use explicit retry")
        core = cli = True
    else:
        if event_name == "push":
            require(event.get("ref") == context_ref and event.get("after") == context_sha,
                    "publication request checkout differs from the push")
            tag = validate_tag(state.request(context_sha), stable=True)
            require(state.request("refs/remotes/origin/main") == tag,
                    "explicit request was superseded")
            core = cli = True
        elif event_name == "workflow_dispatch":
            inputs = event.get("inputs") or {}
            tag = validate_tag(inputs.get("tag"))
            package = inputs.get("package")
            if package == "automatic":
                validate_tag(tag, stable=True)
                continuation = (
                    dispatch_integer(inputs.get("release_run_id"), "Release run ID"),
                    dispatch_integer(inputs.get("release_run_attempt"), "Release attempt"),
                    validate_sha(inputs.get("release_sha")),
                )
                core = cli = True
            else:
                require(package in PACKAGES, "choose exactly one registered package")
                require(all(inputs.get(key) in (None, "") for key in
                            ("release_run_id", "release_run_attempt", "release_sha")),
                        "automatic provenance inputs require the automatic route")
                core, cli = package == PACKAGES[0], package == PACKAGES[1]
        else:
            raise GateError("unsupported event for publication")
        sha = validate_sha(state.resolve_tag(tag))
        require(state.is_ancestor(sha), "release tag is outside production history")
        require("v" + state.version(sha) == tag, "tag does not match the workspace version")
        if continuation is None:
            run = find_successful_run(state, sha, tag)
        else:
            run_id, attempt, observed_sha = continuation
            require(sha == observed_sha, "tag moved since automatic continuation")
            run = state.run(run_id)
            require(run.get("id") == run_id and type(run.get("run_attempt")) is int
                    and run["run_attempt"] == attempt, "stale automatic Release completion")
            verify_selected_run(state, run, sha, tag)
            require(state.resolve_tag(tag) == sha, "tag no longer identifies Release's tested commit")
            require(state.latest_release_tag() == tag, "stale stable Release; use explicit retry")
    release = state.release(tag)
    validate_release(release, tag)
    if "-" not in tag:
        validate_manifest(release, state.manifest(tag), sha, tag)
    return Plan(tag, sha, run["id"], run["run_attempt"], core, cli)


class GitHub:
    """Read-only repository and GitHub API queries; only local refs are refreshed."""

    def git(self, *args):
        return subprocess.check_output(["git", *args], text=True).strip()

    def refresh(self):
        # Fetch tags explicitly even if the workflow checked out an older main commit.
        self.git("fetch", "--force", "--prune", "--prune-tags", "--tags", "origin",
                 "+refs/heads/main:refs/remotes/origin/main")

    def resolve_tag(self, tag):
        return self.git("rev-parse", "--verify", "refs/tags/" + validate_tag(tag) + "^{commit}")

    def is_ancestor(self, sha):
        return subprocess.run(
            ["git", "merge-base", "--is-ancestor", validate_sha(sha), "refs/remotes/origin/main"],
            check=False).returncode == 0

    def version(self, sha):
        return tomllib.loads(self.git("show", validate_sha(sha) + ":Cargo.toml"))["workspace"]["package"]["version"]

    def subject(self, sha):
        return self.git("show", "-s", "--format=%s", validate_sha(sha))

    def request(self, ref):
        require(ref == "refs/remotes/origin/main" or SHA_RE.fullmatch(ref), "invalid request ref")
        return self.git("show", ref + ":" + REQUEST_PATH)

    def api(self, endpoint):
        return json.loads(subprocess.check_output(
            ["gh", "api", "-H", "Accept: application/vnd.github+json",
             "repos/" + REPO + "/" + endpoint], text=True))

    def pages(self, endpoint, key):
        results = []
        joiner = "&" if "?" in endpoint else "?"
        for page in range(1, 21):
            data = self.api(f"{endpoint}{joiner}per_page=100&page={page}")
            count = data["total_count"]
            results.extend(data[key])
            if len(results) >= count:
                require(len(results) == count, "inconsistent API pagination")
                return results
            require(bool(data[key]), "incomplete API pagination")
        raise GateError("too many API results to verify safely")

    def workflow_id(self):
        return self.api("actions/workflows/release.yml")["id"]

    def run(self, run_id):
        return self.api(f"actions/runs/{positive_integer(run_id, 'Release run ID')}")

    def jobs(self, run_id, attempt):
        # A partial rerun is not a new complete validation of all release gates.
        return self.pages(f"actions/runs/{run_id}/attempts/{attempt}/jobs", "jobs")

    def runs(self, sha):
        return self.pages("actions/workflows/release.yml/runs?event=push&status=success&head_sha="
                          + validate_sha(sha), "workflow_runs")

    def release(self, tag):
        return self.api("releases/tags/" + validate_tag(tag))

    def latest_release_tag(self):
        latest = self.api("releases/latest")
        validate_release(latest, validate_tag(latest.get("tag_name"), stable=True))
        return latest["tag_name"]

    def manifest(self, tag):
        with tempfile.TemporaryDirectory() as directory:
            subprocess.run(
                ["gh", "release", "download", validate_tag(tag), "--repo", REPO,
                 "--pattern", "package-manifest.json", "--dir", directory], check=True, stdout=sys.stderr)
            return (Path(directory) / "package-manifest.json").read_bytes()


def registry_status(raw, package, version):
    """Return present/missing; malformed or yanked evidence is not absence."""
    require(package in PACKAGES, "unknown package")
    validate_tag("v" + version)
    rows = [json.loads(line) for line in raw.splitlines() if line.strip()]
    require(bool(rows), "empty registry index response")
    matches = []
    for row in rows:
        require(isinstance(row, dict) and row.get("name") == package
                and isinstance(row.get("vers"), str) and type(row.get("yanked")) is bool,
                "malformed registry index entry")
        if row["vers"] == version:
            matches.append(row)
    require(len(matches) <= 1, "duplicate registry version")
    require(not any(row["yanked"] for row in matches), f"{package} {version} is yanked")
    return "present" if matches else "missing"


def query_registry(package, version, wait=False):
    require(package in PACKAGES, "unknown package")
    for attempt in range(30 if wait else 1):
        raw = subprocess.check_output(
            ["curl", "-fsS", "--retry", "4", "--max-time", "30",
             "-H", "Cache-Control: no-cache", "https://index.crates.io/un/co/" + package],
            text=True)
        status = registry_status(raw, package, version)
        if not wait or status == "present":
            return status
        if attempt < 29:
            time.sleep(10)
    raise GateError(f"{package} {version} was not indexed")


def publication_needs(core_status, cli_status, core, cli):
    """Retry only missing requested crates; the CLI always depends on core."""
    require(core_status in ("present", "missing"), "unknown core registry status")
    require(not cli or cli_status in ("present", "missing"), "unknown CLI registry status")
    require(core or cli, "no packages selected")
    require(core or core_status == "present", "manual CLI publication requires exact core version first")
    return core and core_status == "missing", cli and cli_status == "missing"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    gate = commands.add_parser("plan")
    gate.add_argument("--recheck", action="store_true", help="compare against the pre-approval plan")
    registry = commands.add_parser("registry")
    registry.add_argument("package", choices=PACKAGES)
    registry.add_argument("version")
    registry.add_argument("--wait", action="store_true")
    registry_plan = commands.add_parser("registry-plan")
    registry_plan.add_argument("version")
    registry_plan.add_argument("--core", choices=("true", "false"), required=True)
    registry_plan.add_argument("--cli", choices=("true", "false"), required=True)
    args = parser.parse_args()
    try:
        if args.command == "registry":
            print(query_registry(args.package, args.version, args.wait))
        elif args.command == "registry-plan":
            core, cli = args.core == "true", args.cli == "true"
            core_status = query_registry("uncopy-core", args.version)
            cli_status = query_registry("uncopy", args.version) if cli else None
            publish_core, publish_cli = publication_needs(core_status, cli_status, core, cli)
            print("core=" + str(publish_core).lower())
            print("cli=" + str(publish_cli).lower())
        else:
            event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
            plan = plan_publication(os.environ["GITHUB_EVENT_NAME"], event,
                                    os.environ["GITHUB_SHA"], os.environ["GITHUB_REF"],
                                    os.environ["GITHUB_REPOSITORY"], GitHub())
            outputs = plan.outputs() if plan else {"publish": "false"}
            if args.recheck:
                require(plan is not None, "release became ineligible after approval")
                for name, value in outputs.items():
                    require(value == os.environ["EXPECTED_" + name.upper()],
                            f"publication plan changed: {name}")
            else:
                for name, value in outputs.items():
                    print(f"{name}={value}")
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"Publication refused: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
