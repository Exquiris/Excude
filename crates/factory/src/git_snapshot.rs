//! Capture a pinned committed tree for objective execution input. Git plumbing
//! reads exact blobs without worktree filters, checkout, or remote fetches.
use crate::boundary::{EntryKind, Snapshot, MAX_SNAPSHOT_BYTES, MAX_SNAPSHOT_ENTRIES};
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

const MAX_TREE_LIST_BYTES: u64 = 5 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 128;

pub struct CommittedHead {
    pub repository: PathBuf,
    pub revision: String,
    pub tree: String,
}

impl CommittedHead {
    pub async fn resolve(repository: &Path) -> Result<Self> {
        let repository = repository
            .canonicalize()
            .context("repository unavailable")?;
        let root = text(&repository, &["rev-parse", "--show-toplevel"]).await?;
        ensure!(
            Path::new(&root).canonicalize()? == repository,
            "configured path must be the Git repository root"
        );
        let revision = text(&repository, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
        ensure!(valid_oid(&revision), "invalid Git commit identity");
        let tree = text(
            &repository,
            &["rev-parse", "--verify", &format!("{revision}^{{tree}}")],
        )
        .await?;
        ensure!(
            valid_oid(&tree) && tree.len() == revision.len(),
            "invalid Git tree identity"
        );
        Ok(Self {
            repository,
            revision,
            tree,
        })
    }

    pub async fn snapshot(&self) -> Result<Snapshot> {
        timeout(Duration::from_secs(30), self.read_snapshot())
            .await
            .context("committed tree capture timed out")?
    }

    async fn read_snapshot(&self) -> Result<Snapshot> {
        let list = bounded_output(
            &self.repository,
            &["ls-tree", "-r", "-z", "-l", &self.tree],
            MAX_TREE_LIST_BYTES,
        )
        .await
        .context("listing committed tree")?;
        let entries = parse_entries(&list, self.tree.len())?;
        let mut reader = git(&self.repository)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .spawn()
            .context("starting Git blob reader")?;
        let mut stdin = reader.stdin.take().context("missing Git input stream")?;
        let mut stdout = BufReader::new(reader.stdout.take().context("missing Git output stream")?);
        let mut files = Vec::with_capacity(entries.len());

        for entry in entries {
            stdin.write_all(entry.oid.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await?;

            let expected = format!("{} blob {}\n", entry.oid, entry.size);
            let mut header = Vec::new();
            (&mut stdout)
                .take(MAX_HEADER_BYTES)
                .read_until(b'\n', &mut header)
                .await?;
            ensure!(
                header == expected.as_bytes(),
                "committed blob is missing or differs from the tree listing"
            );
            let mut bytes = vec![0; entry.size];
            stdout.read_exact(&mut bytes).await?;
            ensure!(stdout.read_u8().await? == b'\n', "invalid Git blob framing");
            files.push((entry.path, entry.kind, bytes));
        }

        drop(stdin);
        let mut trailing = [0];
        ensure!(
            stdout.read(&mut trailing).await? == 0,
            "unexpected Git blob output"
        );
        ensure!(reader.wait().await?.success(), "Git blob reader failed");
        Snapshot::from_entries(files)
    }
}

struct TreeEntry<'a> {
    path: String,
    kind: EntryKind,
    oid: &'a str,
    size: usize,
}

fn parse_entries(listing: &[u8], oid_len: usize) -> Result<Vec<TreeEntry<'_>>> {
    if listing.is_empty() {
        return Ok(Vec::new());
    }
    let listing = listing
        .strip_suffix(&[0])
        .context("incomplete Git tree listing")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    let mut total = 0;
    for item in listing.split(|&byte| byte == 0) {
        ensure!(
            entries.len() < MAX_SNAPSHOT_ENTRIES,
            "snapshot entry limit exceeded"
        );
        let item = std::str::from_utf8(item).context("non-UTF-8 path in committed tree")?;
        let (attributes, path) = item.split_once('\t').context("invalid Git tree entry")?;
        Snapshot::validate_path(path)?;
        ensure!(seen.insert(path), "duplicate path in committed tree");
        let words: Vec<_> = attributes.split_ascii_whitespace().collect();
        let [mode, kind, oid, size] = words.as_slice() else {
            bail!("invalid Git tree attributes");
        };
        let kind = match (*mode, *kind) {
            ("100644", "blob") => EntryKind::Tracked,
            ("100755", "blob") => EntryKind::TrackedExecutable,
            _ => bail!("committed tree contains an unsupported file mode or object type"),
        };
        ensure!(
            oid.len() == oid_len && valid_oid(oid),
            "invalid Git blob identity"
        );
        let size: usize = size.parse().context("invalid committed blob size")?;
        ensure!(size <= MAX_SNAPSHOT_BYTES - total, "snapshot too large");
        total += size;
        entries.push(TreeEntry {
            path: path.into(),
            kind,
            oid,
            size,
        });
    }
    Ok(entries)
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(crate) fn git(repo: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH")
                .as_deref()
                .unwrap_or(OsStr::new("/usr/bin:/bin")),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args(["--no-lazy-fetch", "--no-replace-objects", "-C"])
        .arg(repo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn text(repo: &Path, args: &[&str]) -> Result<String> {
    let bytes = timeout(Duration::from_secs(5), bounded_output(repo, args, 4096))
        .await
        .context("Git reference lookup timed out")??;
    let value = String::from_utf8(bytes)?;
    Ok(value.strip_suffix('\n').unwrap_or(&value).to_owned())
}

async fn bounded_output(repo: &Path, args: &[&str], limit: u64) -> Result<Vec<u8>> {
    let mut child = git(repo)
        .args(args)
        .spawn()
        .context("starting read-only Git capture")?;
    let mut buffer = Vec::new();
    child
        .stdout
        .take()
        .context("missing Git output")?
        .take(limit + 1)
        .read_to_end(&mut buffer)
        .await?;
    ensure!(
        buffer.len() as u64 <= limit,
        "Git capture exceeds output limit"
    );
    ensure!(
        child.wait().await?.success(),
        "read-only Git capture failed"
    );
    Ok(buffer)
}
