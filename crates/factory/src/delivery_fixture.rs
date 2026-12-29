//! Deterministic counter fixture. Only fixed Git plumbing operates on the
//! factory-owned bare repository. No project code, hooks, or model tools run.
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const COUNTER: &str = include_str!("../../../examples/trusted-objective/counter.py");
const TESTS: &str = include_str!("../../../examples/trusted-objective/test_counter.py");
const CORRECTED: &str = "def parse_count(value: str) -> int:\n    count = int(value)\n    if count < 0:\n        raise ValueError(\"count must be non-negative\")\n    return count\n";
const ZERO_TEST: &str =
    "    def test_zero(self):\n        self.assertEqual(parse_count(\"0\"), 0)\n\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Implementation,
    Coverage,
}

pub struct Repo {
    pub path: PathBuf,
    pub branch: String,
}

impl Repo {
    pub fn at(state: &Path, objective: i64) -> Self {
        Self {
            path: state
                .join("objective-fixtures")
                .join(format!("{objective}.git")),
            branch: format!("refs/heads/objective/{objective}"),
        }
    }

    pub fn setup(&self) -> Result<String> {
        let parent = self.path.parent().context("missing fixture directory")?;
        directory(parent)?;
        directory(&self.path)?;
        self.git(&["init", "--bare", "--template=", "--initial-branch=main"])?;
        let base = self.commit(None, COUNTER, TESTS, "Initialize counter fixture")?;
        self.initialize_ref("refs/heads/main", &base)?;
        self.initialize_ref(&self.branch, &base)?;
        Ok(base)
    }

    fn initialize_ref(&self, name: &str, revision: &str) -> Result<()> {
        match self.reference(name)? {
            None => {
                self.git(&["update-ref", name, revision, &"0".repeat(revision.len())])?;
            }
            Some(current) if name == "refs/heads/main" => {
                ensure!(current == revision, "fixture main revision changed");
            }
            Some(_) => {}
        }
        Ok(())
    }

    pub fn require(&self, revision: &str) -> Result<()> {
        ensure!(
            self.reference(&self.branch)?.as_deref() == Some(revision),
            "objective branch changed outside the verified integration"
        );
        Ok(())
    }

    pub fn advance(&self, base: &str, candidate: &str) -> Result<()> {
        if self.reference(&self.branch)?.as_deref() != Some(candidate) {
            self.git(&["update-ref", &self.branch, candidate, base])
                .context("could not advance objective branch from the recorded base")?;
        }
        self.require(candidate)
    }

    pub fn build(&self, base: &str, step: Step, attempt: usize) -> Result<String> {
        // The first implementation is deliberately incomplete. A correction
        // must pass a separate read of its commit before it can be integrated.
        let (counter, tests) = self.sources(base)?;
        match step {
            Step::Implementation => {
                ensure!(
                    counter == COUNTER && tests == TESTS,
                    "unexpected implementation base"
                );
                let implementation = if attempt == 1 {
                    CORRECTED.replace("count < 0", "count <= 0")
                } else {
                    CORRECTED.into()
                };
                self.commit(
                    Some(base),
                    &implementation,
                    &tests,
                    "Implement count validation",
                )
            }
            Step::Coverage => {
                ensure!(
                    counter == CORRECTED && tests == TESTS,
                    "dependent task did not receive the verified implementation"
                );
                self.commit(
                    Some(base),
                    &counter,
                    &coverage(),
                    "Cover zero count regression",
                )
            }
        }
    }

    pub fn verify_delta(&self, base: &str, candidate: &str, step: Step) -> Result<()> {
        let expected = match step {
            Step::Implementation => "counter.py",
            Step::Coverage => "test_counter.py",
        };
        ensure!(
            self.git(&["rev-parse", &format!("{candidate}^")])? == base
                && self.git(&[
                    "diff-tree",
                    "--no-commit-id",
                    "--name-status",
                    "-r",
                    base,
                    candidate
                ])? == format!("M\t{expected}"),
            "candidate changes exceed the task scope or use a stale base"
        );
        Ok(())
    }

    pub fn review(&self, candidate: &str, step: Step) -> Result<bool> {
        let (counter, tests) = self.sources(candidate)?;
        let expected_tests = match step {
            Step::Implementation => TESTS.to_owned(),
            Step::Coverage => coverage(),
        };
        Ok(counter == CORRECTED && tests == expected_tests)
    }

    pub fn verify_combined(&self, base: &str, candidate: &str) -> Result<()> {
        ensure!(
            self.git(&[
                "diff-tree",
                "--no-commit-id",
                "--name-status",
                "-r",
                base,
                candidate
            ])? == "M\tcounter.py\nM\ttest_counter.py",
            "combined changed-file set differs from the approved scope"
        );
        ensure!(
            self.review(candidate, Step::Coverage)?,
            "combined fixture review failed"
        );
        Ok(())
    }

    fn reference(&self, name: &str) -> Result<Option<String>> {
        let output = self.run(&["rev-parse", "--verify", "--quiet", name], None)?;
        // Git may write harmless platform warnings to stderr even when the
        // quiet existence check correctly reports that a ref is absent.
        if output.status.code() == Some(1) && output.stdout.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.checked(output, "rev-parse")?))
    }

    fn sources(&self, revision: &str) -> Result<(String, String)> {
        // Keep the trailing newline for exact comparisons.
        let read = |file| {
            let spec = format!("{revision}:{file}");
            let output = self.run(&["cat-file", "blob", &spec], None)?;
            ensure!(
                output.status.success(),
                "reading fixture blob {file} failed"
            );
            Ok::<_, anyhow::Error>(String::from_utf8(output.stdout)?)
        };
        Ok((read("counter.py")?, read("test_counter.py")?))
    }

    fn commit(
        &self,
        parent: Option<&str>,
        counter: &str,
        tests: &str,
        message: &str,
    ) -> Result<String> {
        let counter = self.input(&["hash-object", "-w", "--stdin"], counter)?;
        let tests = self.input(&["hash-object", "-w", "--stdin"], tests)?;
        let tree = self.input(
            &["mktree"],
            &format!("100644 blob {counter}\tcounter.py\n100644 blob {tests}\ttest_counter.py\n"),
        )?;
        let mut args = vec!["commit-tree", &tree, "-m", message];
        if let Some(parent) = parent {
            args.extend(["-p", parent]);
        }
        self.git(&args)
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        self.checked(self.run(args, None)?, args[0])
    }

    fn input(&self, args: &[&str], input: &str) -> Result<String> {
        self.checked(self.run(args, Some(input))?, args[0])
    }

    fn run(&self, args: &[&str], input: Option<&str>) -> Result<Output> {
        ensure!(
            fs::symlink_metadata(&self.path)?.file_type().is_dir()
                && fs::symlink_metadata(self.path.parent().context("missing fixture directory")?)?
                    .file_type()
                    .is_dir(),
            "fixture repository is not a directory"
        );
        let mut command = Command::new("git");
        command
            .env_clear()
            .env(
                "PATH",
                std::env::var_os("PATH").context("PATH unavailable")?,
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Excude fixture")
            .env("GIT_AUTHOR_EMAIL", "excude@example.invalid")
            .env("GIT_COMMITTER_NAME", "Excude fixture")
            .env("GIT_COMMITTER_EMAIL", "excude@example.invalid")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .current_dir(&self.path)
            .args([
                "--git-dir=.",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut process = command.spawn()?;
        if let Some(input) = input {
            let written = process
                .stdin
                .take()
                .context("Git stdin unavailable")?
                .write_all(input.as_bytes());
            let output = process.wait_with_output()?;
            written?;
            return Ok(output);
        }
        Ok(process.wait_with_output()?)
    }

    fn checked(&self, output: Output, operation: &str) -> Result<String> {
        if !output.status.success() {
            bail!(
                "fixture Git {operation} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8(output.stdout)?.trim().into())
    }
}

fn coverage() -> String {
    TESTS.replace("\n\nif __name__", &format!("\n\n{}if __name__", ZERO_TEST))
}

pub fn policy() -> String {
    // A changed fixture or check contract invalidates stored passes.
    crate::manifest::digest(
        format!("counter-policy-1\n{COUNTER}\n{TESTS}\n{CORRECTED}\n{ZERO_TEST}").as_bytes(),
    )
}

fn directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::symlink_metadata(path)?.file_type().is_dir(),
                "fixture path is not a directory"
            );
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}
