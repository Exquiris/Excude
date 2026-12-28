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
            subprocess.run(["git", "-C", str(repo), "-c", "core.hooksPath=/dev/null",
                            "-c", "user.name=Synthetic", "-c", "user.email=synthetic@example.invalid",
                            *args], check=True, capture_output=True)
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
        result = check()
        assert result.returncode != 0
        report = json.loads(result.stdout)
        assert report["plan_valid"] and not report["execution_ready"]
        assert report["provider"] == "codex" and report["task_order"] == ["build", "verify"]
        assert json.loads(check().stdout)["draft_digest"] == report["draft_digest"]
        plan["tasks"][0]["depends_on"] = ["verify"]
        assert "dependency cycle" in check().stderr
        plan["tasks"][0]["depends_on"] = []
        plan["tasks"][1]["role"] = "approval"
        assert check().returncode != 0
        assert (repo / "fixture.txt").read_text() == "synthetic fixture\n"
        print("Preflight: valid draft blocked; stable digest, cycle and role rejection verified")


if __name__ == "__main__":
    main()
