"""Exercise read-only objective preflight with a disposable Git fixture."""
import json
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]


def main():
    with tempfile.TemporaryDirectory() as temp:
        directory = pathlib.Path(temp)
        repo = directory / "project"
        repo.mkdir()
        def git(*args):
            return subprocess.run(["git", "-C", str(repo), "-c", "core.hooksPath=/dev/null",
                            "-c", "user.name=Synthetic", "-c", "user.email=synthetic@example.invalid",
                            *args], check=True, capture_output=True, text=True).stdout.strip()
        git("init")
        (repo / "fixture.txt").write_text("synthetic fixture\n")
        git("add", "fixture.txt")
        git("commit", "-m", "Synthetic fixture")
        config = (ROOT / "config/factory.toml").read_text().replace(
            'repo = "workspace/project"', "repo = " + json.dumps(str(repo)))
        config = config.replace('mode = "mock"', 'mode = "codex"')
        config_path = directory / "config.toml"
        config_path.write_text(config)
        plan = dict(version=1, title="Synthetic objective", repository=str(repo),
                    max_workers=2, max_attempts=2, timeout_secs=600, tasks=[
                        dict(key="build", title="Build", role="native", objective="Update fixture",
                             acceptance="Fixture is updated"),
                        dict(key="verify", title="Verify", role="qa", objective="Check fixture",
                             acceptance="Fixture checks pass", depends_on=["build"])])
        plan_path = directory / "plan.json"
        def check():
            plan_path.write_text(json.dumps(plan))
            return subprocess.run([str(ROOT / "target/debug/software-factory"), "--config", str(config_path),
                                   "--check-objective-plan", str(plan_path)], cwd=ROOT,
                                  text=True, capture_output=True, check=False)
        binary = ROOT / "target/debug/software-factory"
        for args in (["--verify-vm-executor"], [
            "--check-objective-plan", str(plan_path), "--verify-vm-executor", "--live",
        ]):
            blocked = subprocess.run([str(binary), *args], cwd=ROOT, text=True,
                                     capture_output=True, timeout=4)
            assert blocked.returncode != 0 and "Choose one VM verification" in blocked.stderr

        staging_with_live = subprocess.run([
            str(binary), "--stage-objective-candidate", str(plan_path),
            str(directory / "return.json"), str(directory / "review"), "--live",
        ], cwd=ROOT, text=True, capture_output=True, timeout=4)
        assert staging_with_live.returncode != 0
        assert "Candidate staging cannot be combined with dispatch" in staging_with_live.stderr
        assert not (directory / "review").exists()

        result = check()
        assert result.returncode != 0
        report = json.loads(result.stdout)
        assert report["plan_valid"] and not report["execution_ready"]
        assert report["provider"] == "codex" and report["task_order"] == ["build", "verify"]
        assert report["source_snapshot_error"] is None and report["source_snapshot"]["files"] == 1
        assert report["source_snapshot"]["bytes"] == len(b"synthetic fixture\n")
        fixture = repo / "fixture.txt"
        fixture.write_text("uncommitted change\n")
        (repo / "untracked.txt").write_text("untracked content\n")
        unchanged = json.loads(check().stdout)
        assert unchanged["draft_digest"] == report["draft_digest"]
        assert unchanged["source_snapshot"] == report["source_snapshot"]

        blob = git("rev-parse", "HEAD:fixture.txt")
        git("update-index", "--cacheinfo", f"100755,{blob},fixture.txt")
        git("commit", "-m", "Preserve executable mode")
        executable = json.loads(check().stdout)
        assert executable["source_snapshot"]["digest"] != report["source_snapshot"]["digest"]
        assert executable["source_snapshot"]["bytes"] == report["source_snapshot"]["bytes"]

        (repo / "link").symlink_to("fixture.txt")
        git("add", "link")
        git("commit", "-m", "Add unsupported link")
        unsupported = json.loads(check().stdout)
        assert unsupported["source_snapshot"] is None and not unsupported["execution_ready"]
        assert "unsupported file mode" in unsupported["source_snapshot_error"]
        plan["tasks"][0]["depends_on"] = ["verify"]
        assert "dependency cycle" in check().stderr
        plan["tasks"][0]["depends_on"] = []
        plan["tasks"][1]["role"] = "approval"
        assert check().returncode != 0
        assert (repo / "fixture.txt").read_text() == "uncommitted change\n"
        print("Preflight: live blocked; committed bytes, executable mode, link, cycle and role checks passed")


if __name__ == "__main__":
    main()
