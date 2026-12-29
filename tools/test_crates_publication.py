"""Offline adversarial and retry controls for the crates.io publication planner."""
import copy
from contextlib import redirect_stdout, redirect_stderr
import io
import hashlib
import json
from pathlib import Path
import unittest
from unittest.mock import patch

from plan_crates_publication import (
    GateError, REPO, RELEASE_PATH, STABLE_JOBS, plan_publication, registry_status,
    publication_needs, main,
)

SHA = "a" * 40
OTHER = "b" * 40
TAG = "v0.6.5"
RUN_ID = 51006867009
WORKFLOW_ID = 449596896
REPOSITORY = {"full_name": REPO, "id": 1492439277}


def run_fixture():
    return {
        "id": RUN_ID, "run_attempt": 1, "workflow_id": WORKFLOW_ID,
        "head_sha": SHA, "head_branch": "main", "event": "push",
        "name": "Release", "path": RELEASE_PATH, "status": "completed",
        "conclusion": "success", "repository": REPOSITORY.copy(),
        "head_repository": REPOSITORY.copy(),
    }


def job_fixture():
    # Match the published 0.6.5 workflow's effective job/step names.
    steps = {
        "version": ["Require release commit on production history",
                    "Validate release metadata and dated changelog",
                    "Verify the tag matches the workspace version"],
        "publish": ["Validate installer provenance", "Tag the tested release commit",
                    "Publish GitHub release"],
    }
    return [
        {"name": name, "run_id": RUN_ID, "head_sha": SHA, "run_attempt": 1,
         "status": "completed", "conclusion": "success",
         "steps": [{"name": step, "status": "completed", "conclusion": "success"}
                   for step in steps.get(name, [])]}
        for name in sorted(STABLE_JOBS)
    ]


def asset_fixture(tag=TAG):
    installer_digest = "c" * 64
    manifest = json.dumps({
        "schema": 1, "commit": SHA, "version": tag[1:],
        "host": "x86_64-pc-windows-msvc", "installer_name": "uncopy-windows-x64-setup.exe",
        "installer_sha256": installer_digest,
    }).encode()
    release = {"tag_name": tag, "draft": False, "prerelease": "-" in tag, "assets": [
        {"name": "package-manifest.json", "state": "uploaded",
         "digest": "sha256:" + hashlib.sha256(manifest).hexdigest()},
        {"name": "uncopy-windows-x64-setup.exe", "state": "uploaded",
         "digest": "sha256:" + installer_digest},
    ]}
    return release, manifest


class FakeGitHub:
    def __init__(self):
        self.live = run_fixture()
        self.job_list = job_fixture()
        self.tag_sha = SHA
        self.ancestor = True
        self.tag = TAG
        self.commit_subject = "Release " + TAG
        self.latest = TAG
        self.request_tag = TAG
        self.latest_request_tag = TAG
        self.release_data, self.manifest_data = asset_fixture()
        self.run_reads = 0

    def refresh(self):
        pass

    def resolve_tag(self, tag):
        return self.tag_sha

    def is_ancestor(self, sha):
        return self.ancestor and sha == SHA

    def version(self, sha):
        return self.tag[1:]

    def subject(self, sha):
        return self.commit_subject

    def request(self, ref):
        return self.request_tag if ref == OTHER else self.latest_request_tag

    def workflow_id(self):
        return WORKFLOW_ID

    def run(self, run_id):
        self.run_reads += 1
        return copy.deepcopy(self.live)

    def jobs(self, run_id, attempt):
        return copy.deepcopy(self.job_list)

    def runs(self, sha):
        return [self.live]

    def release(self, tag):
        return copy.deepcopy(self.release_data)

    def latest_release_tag(self):
        return self.latest

    def manifest(self, tag):
        return self.manifest_data


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.state = FakeGitHub()
        self.event = {"action": "completed", "repository": REPOSITORY.copy(),
                      "workflow_run": run_fixture()}

    def plan(self, event_name="workflow_run", event=None, ref="refs/heads/main", repo=REPO):
        return plan_publication(event_name, self.event if event is None else event,
                                OTHER, ref, repo, self.state)

    def test_exact_stable_release(self):
        plan = self.plan()
        self.assertEqual((plan.tag, plan.sha, plan.run_id, plan.run_attempt),
                         (TAG, SHA, RUN_ID, 1))
        self.assertTrue(plan.core and plan.cli)

    def test_stable_tag_push(self):
        self.event["workflow_run"]["head_branch"] = self.state.live["head_branch"] = TAG
        self.state.commit_subject = "Accepted candidate"
        self.assertEqual(self.plan().sha, SHA)

    def test_ordinary_push_green_but_skipped(self):
        self.state.commit_subject = "Update README"
        for job in self.state.job_list:
            job["conclusion"] = "skipped"
        self.assertIsNone(self.plan())

    def test_failed_or_non_push_completion_ignored(self):
        changes = [{"conclusion": "failure"}, {"conclusion": "cancelled"}, {"event": "pull_request"}]
        for change in changes:
            with self.subTest(change=change):
                event = copy.deepcopy(self.event)
                event["workflow_run"].update(change)
                self.assertIsNone(self.plan(event=event))

    def test_no_prerelease_auto_publish(self):
        tag = self.state.tag = "v0.6.6-rc.1"
        self.state.commit_subject = "Release " + tag
        self.assertIsNone(self.plan())

    def test_wrong_repository_ref_event(self):
        with self.assertRaises(GateError):
            self.plan(repo="fork/uncopy")
        with self.assertRaises(GateError):
            self.plan(ref="refs/heads/feature")
        with self.assertRaises(GateError):
            self.plan(event_name="pull_request")

    def test_live_run_failure_despite_green_payload(self):
        self.state.live["conclusion"] = "failure"
        with self.assertRaises(GateError):
            self.plan()

    def test_stale_attempt(self):
        self.state.live["run_attempt"] = 2
        with self.assertRaisesRegex(GateError, "stale"):
            self.plan()

    def test_jobs_must_belong_to_current_complete_attempt(self):
        self.state.live["run_attempt"] = self.event["workflow_run"]["run_attempt"] = 2
        for job in self.state.job_list:
            job["run_attempt"] = 2
        self.assertEqual(self.plan().run_attempt, 2)
        for previous in (1, True, None):
            with self.subTest(previous=previous):
                self.state.job_list[-1]["run_attempt"] = previous
                with self.assertRaises(GateError):
                    self.plan()

    def test_attempt_changes_during_gate(self):
        original = self.state.run

        def changing(run_id):
            run = original(run_id)
            if self.state.run_reads >= 2:
                run["run_attempt"] = 2
            return run

        self.state.run = changing
        with self.assertRaisesRegex(GateError, "changed"):
            self.plan()

    def test_nonrelease_workflow_or_foreign_head(self):
        for key, value in [
            ("path", ".github/workflows/other.yml"),
            ("name", "Other"), ("workflow_id", -1),
            ("head_repository", {"full_name": "fork/uncopy", "id": 3}),
            ("head_sha", OTHER), ("head_branch", "feature"),
        ]:
            with self.subTest(key=key):
                self.state = FakeGitHub()
                self.state.live[key] = value
                with self.assertRaises(GateError):
                    self.plan()

    def test_reject_all_skipped_jobs_missing_job_or_step(self):
        for kind in ("missing", "skipped", "failed", "wrong-sha", "missing-step", "duplicate"):
            with self.subTest(kind=kind):
                self.state = FakeGitHub()
                jobs = self.state.job_list
                if kind == "missing":
                    jobs.pop()
                elif kind == "skipped":
                    jobs[0]["conclusion"] = "skipped"
                elif kind == "failed":
                    jobs[0]["conclusion"] = "failure"
                elif kind == "wrong-sha":
                    jobs[0]["head_sha"] = OTHER
                elif kind == "missing-step":
                    next(job for job in jobs if job["name"] == "publish")["steps"].pop()
                else:
                    jobs.append(copy.deepcopy(jobs[0]))
                with self.assertRaises(GateError):
                    self.plan()

    def test_tag_moved_or_unreachable_commit(self):
        self.state.tag_sha = OTHER
        with self.assertRaisesRegex(GateError, "tag no longer"):
            self.plan()
        self.state.tag_sha = SHA
        self.state.ancestor = False
        with self.assertRaisesRegex(GateError, "not on"):
            self.plan()

    def test_stale_stable_release(self):
        self.state.latest = "v0.6.6"
        with self.assertRaisesRegex(GateError, "stale stable"):
            self.plan()

    def test_unpublished_wrong_release_or_assets(self):
        for mutate in (
            lambda release: release.update(draft=True),
            lambda release: release.update(prerelease=True),
            lambda release: release.update(tag_name="v0.6.4"),
            lambda release: release["assets"].pop(),
            lambda release: release["assets"][0].update(digest="sha256:wrong"),
            lambda release: release["assets"][1].update(digest="sha256:wrong"),
        ):
            self.state = FakeGitHub()
            mutate(self.state.release_data)
            with self.assertRaises(GateError):
                self.plan()

    def test_wrong_manifest_source_even_with_consistent_asset_digest(self):
        manifest = json.loads(self.state.manifest_data)
        manifest["commit"] = OTHER
        self.state.manifest_data = json.dumps(manifest).encode()
        self.state.release_data["assets"][0]["digest"] = (
            "sha256:" + hashlib.sha256(self.state.manifest_data).hexdigest())
        with self.assertRaisesRegex(GateError, "does not describe"):
            self.plan()

    def test_explicit_push_retry_and_superseded_request(self):
        event = {"repository": REPOSITORY, "ref": "refs/heads/main", "after": OTHER}
        plan = self.plan("push", event)
        self.assertTrue(plan.core and plan.cli)
        self.state.latest_request_tag = "v0.6.6"
        with self.assertRaisesRegex(GateError, "superseded"):
            self.plan("push", event)

    def dispatched_completion(self, plan=None):
        plan = plan or self.plan()
        return {"repository": REPOSITORY.copy(), "inputs": {
            "tag": plan.tag, "package": "automatic", "release_sha": plan.sha,
            "release_run_id": str(plan.run_id), "release_run_attempt": str(plan.run_attempt),
        }}

    def test_automatic_dispatch_matches_read_only_completion(self):
        plan = self.plan()
        self.assertEqual(self.plan("workflow_dispatch", self.dispatched_completion(plan)), plan)
        # Exact stable tag pushes remain eligible without a Release subject.
        self.state.live["head_branch"] = self.event["workflow_run"]["head_branch"] = TAG
        self.state.commit_subject = "Accepted candidate"
        plan = self.plan()
        self.assertEqual(self.plan("workflow_dispatch", self.dispatched_completion(plan)), plan)

    def test_automatic_dispatch_refuses_incomplete_or_noncanonical_provenance(self):
        event = self.dispatched_completion()
        for key in ("release_run_id", "release_run_attempt", "release_sha"):
            bad = copy.deepcopy(event)
            del bad["inputs"][key]
            with self.subTest(missing=key), self.assertRaises(GateError):
                self.plan("workflow_dispatch", bad)
        for key, value in (
            ("release_run_id", "0"), ("release_run_id", "1\nsha=other"),
            ("release_run_id", RUN_ID), ("release_run_id", "9" * 20),
            ("release_run_attempt", "01"), ("release_run_attempt", "2"),
            ("release_sha", OTHER), ("release_sha", "not-a-sha"),
        ):
            bad = copy.deepcopy(event)
            bad["inputs"][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(GateError):
                self.plan("workflow_dispatch", bad)
        bad = copy.deepcopy(event)
        bad["inputs"]["release_run_id"] = str(RUN_ID + 1)
        with self.assertRaisesRegex(GateError, "stale"):
            self.plan("workflow_dispatch", bad)

    def test_automatic_dispatch_rechecks_live_release_after_bridge(self):
        event = self.dispatched_completion()
        for mutate in (
            lambda s: s.live.update(run_attempt=2),
            lambda s: s.live.update(conclusion="failure"),
            lambda s: s.live.update(workflow_id=WORKFLOW_ID + 1),
            lambda s: s.live.update(head_repository={"full_name": "fork/uncopy", "id": 3}),
            lambda s: s.job_list.pop(),
            lambda s: setattr(s, "latest", "v0.6.6"),
            lambda s: setattr(s, "tag_sha", OTHER),
            lambda s: setattr(s, "ancestor", False),
            lambda s: s.release_data.update(draft=True),
            lambda s: s.release_data["assets"].pop(),
        ):
            self.state = FakeGitHub()
            mutate(self.state)
            with self.subTest(mutate=mutate), self.assertRaises(GateError):
                self.plan("workflow_dispatch", event)

    def test_no_prerelease_or_mixed_manual_automatic_inputs(self):
        event = self.dispatched_completion()
        event["inputs"]["tag"] = "v0.6.6-rc.1"
        with self.assertRaises(GateError):
            self.plan("workflow_dispatch", event)
        event = self.dispatched_completion()
        event["inputs"]["package"] = "uncopy"
        with self.assertRaisesRegex(GateError, "automatic provenance"):
            self.plan("workflow_dispatch", event)
        # GitHub's manual dispatch UI may send optional fields as empty strings.
        event["inputs"].update(release_run_id="", release_run_attempt="", release_sha="")
        self.assertTrue(self.plan("workflow_dispatch", event).cli)

    def test_automatic_recheck_refuses_rerun_after_approval(self):
        plan = self.plan()
        event = self.dispatched_completion(plan)
        env = {
            "GITHUB_EVENT_PATH": "event.json", "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_SHA": OTHER, "GITHUB_REF": "refs/heads/main", "GITHUB_REPOSITORY": REPO,
            **{"EXPECTED_" + key.upper(): value for key, value in plan.outputs().items()},
        }

        def invoke():
            with patch("sys.argv", ["plan_crates_publication.py", "plan", "--recheck"]), \
                    patch.dict("os.environ", env, clear=True), \
                    patch("plan_crates_publication.Path.read_text", return_value=json.dumps(event)), \
                    patch("plan_crates_publication.GitHub", return_value=self.state), \
                    redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                return main()
        self.assertEqual(invoke(), 0)
        self.state.live["run_attempt"] = 2
        self.assertEqual(invoke(), 1)

    def test_manual_per_crate_retry(self):
        for package in ("uncopy-core", "uncopy"):
            event = {"repository": REPOSITORY, "inputs": {"tag": TAG, "package": package}}
            plan = self.plan("workflow_dispatch", event)
            self.assertEqual((plan.core, plan.cli), (package == "uncopy-core", package == "uncopy"))

    def test_manual_retry_requires_verified_run(self):
        event = {"repository": REPOSITORY, "inputs": {"tag": TAG, "package": "uncopy"}}
        self.state.live["conclusion"] = "failure"
        with self.assertRaisesRegex(GateError, "no successful"):
            self.plan("workflow_dispatch", event)

    def test_manual_injection_and_invalid_package_rejected(self):
        for tag, package in (("v0.6.5\nsha=other", "uncopy"), (TAG, "other"),
                             ("refs/heads/main", "uncopy-core")):
            event = {"repository": REPOSITORY, "inputs": {"tag": tag, "package": package}}
            with self.assertRaises(GateError):
                self.plan("workflow_dispatch", event)

    def test_cli_recheck_refuses_changed_plan_after_approval(self):
        plan = self.plan()
        env = {
            "GITHUB_EVENT_PATH": "event.json", "GITHUB_EVENT_NAME": "workflow_run",
            "GITHUB_SHA": OTHER, "GITHUB_REF": "refs/heads/main", "GITHUB_REPOSITORY": REPO,
            **{"EXPECTED_" + key.upper(): value for key, value in plan.outputs().items()},
        }
        def invoke():
            with patch("sys.argv", ["plan_crates_publication.py", "plan", "--recheck"]), \
                    patch.dict("os.environ", env, clear=True), \
                    patch("plan_crates_publication.Path.read_text", return_value=json.dumps(self.event)), \
                    patch("plan_crates_publication.GitHub", return_value=self.state), \
                    redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                return main()
        self.assertEqual(invoke(), 0)
        env["EXPECTED_SHA"] = OTHER
        self.assertEqual(invoke(), 1)
        env["EXPECTED_SHA"] = SHA
        self.state.tag_sha = OTHER
        self.assertEqual(invoke(), 1)

    def test_manual_prerelease(self):
        tag = self.state.tag = "v0.6.6-rc.1"
        self.state.commit_subject = "Release " + tag
        self.state.release_data, self.state.manifest_data = asset_fixture(tag)
        event = {"repository": REPOSITORY, "inputs": {"tag": tag, "package": "uncopy-core"}}
        self.assertTrue(self.plan("workflow_dispatch", event).core)


class WorkflowRoutingTest(unittest.TestCase):
    def test_only_supported_events_enter_oidc_workflow(self):
        workflows = Path(__file__).resolve().parents[1] / ".github" / "workflows"
        publisher = (workflows / "crates-publish.yml").read_text(encoding="utf-8")
        bridge = (workflows / "crates-continue.yml").read_text(encoding="utf-8")
        # No workflow_run event on the registered OIDC workflow, and no OIDC,
        # publish commands, protected environment or artifact use in the bridge.
        self.assertNotIn("\n  workflow_run:", publisher)
        self.assertIn("\n  workflow_dispatch:", publisher)
        self.assertIn("\n  push:", publisher)
        self.assertIn("environment: crates-io", publisher)
        self.assertIn("id-token: write", publisher)
        self.assertIn("plan --recheck", publisher)
        self.assertIn("\n  workflow_run:", bridge)
        for forbidden in ("id-token:", "environment:", "cargo publish",
                          "crates-io-auth-action", "download-artifact", "actions/cache"):
            self.assertNotIn(forbidden, bridge)
        self.assertIn("ref: ${{ github.sha }}", bridge)
        self.assertIn("persist-credentials: false", bridge)
        self.assertIn("gh workflow run crates-publish.yml --repo uberfap/uncopy --ref main", bridge)
        for input_field in ("release_run_id", "release_run_attempt", "release_sha"):
            self.assertIn("-f " + input_field + "=", bridge)
        self.assertEqual(bridge.count("actions: write"), 1)


class RegistryTest(unittest.TestCase):
    package = "uncopy-core"
    version = "0.6.5"

    def row(self, version="0.6.5", yanked=False, package="uncopy-core"):
        return json.dumps({"name": package, "vers": version, "yanked": yanked})

    def test_valid_index_and_idempotent_retry(self):
        self.assertEqual(registry_status(self.row(), self.package, self.version), "present")
        self.assertEqual(registry_status(self.row("0.6.4"), self.package, self.version), "missing")
        self.assertEqual(publication_needs("missing", "missing", True, True), (True, True))
        self.assertEqual(publication_needs("present", "missing", True, True), (False, True))
        self.assertEqual(publication_needs("present", "present", True, True), (False, False))
        self.assertEqual(publication_needs("present", None, True, False), (False, False))
        self.assertEqual(publication_needs("missing", None, True, False), (True, False))
        self.assertEqual(publication_needs("present", "missing", False, True), (False, True))

    def test_cli_retry_requires_indexed_core(self):
        with self.assertRaisesRegex(GateError, "core version first"):
            publication_needs("missing", "missing", False, True)

    def test_yanked_duplicate_malformed_index_not_treated_as_missing(self):
        for raw in (self.row(yanked=True), self.row() + "\n" + self.row(), "",
                    "malformed JSON", self.row(package="other"), self.row(yanked="false"),
                    json.dumps({"name": self.package, "vers": self.version})):
            with self.subTest(raw=raw):
                with self.assertRaises(ValueError):
                    registry_status(raw, self.package, self.version)


if __name__ == "__main__":
    unittest.main()
