use anyhow::{bail, Context, Result};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const FORMAT_MARKER: &str = "excude-lock-v2";

/// Holds an OS advisory lock for one factory state directory.
///
/// The lock file deliberately remains on disk. The kernel releases the lock on
/// process exit, so a crash cannot leave an authoritative stale lock behind.
pub(crate) struct InstanceLock {
    file: File,
}

impl InstanceLock {
    pub(crate) fn acquire(path: &Path) -> Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("open factory lock {}", path.display()))?;

        file.try_lock().with_context(|| {
            format!("factory is already running (lock held): {}", path.display())
        })?;

        let mut prior = String::new();
        file.read_to_string(&mut prior)
            .context("read factory lock metadata")?;

        // Older Excude releases used create_new and wrote only a PID, without
        // an OS lock. Refuse to take over if that legacy process is still alive.
        if !prior.is_empty() && !prior.starts_with(FORMAT_MARKER) {
            let pid = prior.trim().parse::<u32>().with_context(|| {
                format!(
                    "unrecognized legacy factory lock contents at {}",
                    path.display()
                )
            })?;
            if process_is_alive(pid) {
                bail!(
                    "legacy factory process PID {pid} is still running; stop it before upgrading the lock at {}",
                    path.display()
                );
            }
        }

        file.set_len(0)
            .context("clear stale factory lock metadata")?;
        file.seek(SeekFrom::Start(0))
            .context("rewind factory lock metadata")?;
        writeln!(file, "{FORMAT_MARKER} pid={}", std::process::id())
            .context("write factory lock metadata")?;
        file.sync_all().context("sync factory lock metadata")?;

        Ok(Self { file })
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Clear the diagnostic marker while the advisory lock is still held.
        // Do not unlink the file, which could split lock ownership across inodes.
        let _ = self.file.set_len(0);
        let _ = self.file.unlock();
    }
}

#[cfg(unix)]
fn process_is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: kill(pid, 0) performs an existence/permission check and sends no signal.
    let result = unsafe { libc::kill(pid, 0) };
    if result == 0 {
        return true;
    }
    // EPERM means a process exists but cannot be inspected by this user.
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn process_is_alive(_pid: u32) -> bool {
    // Unknown legacy lock formats fail closed on platforms without this probe.
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_lock(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "factory-lock-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn lock_reacquires_after_clean_drop_and_keeps_file() {
        let path = temp_lock("reacquire");
        {
            let _first = InstanceLock::acquire(&path).unwrap();
            assert!(InstanceLock::acquire(&path).is_err());
        }
        assert!(path.exists());
        let _second = InstanceLock::acquire(&path).unwrap();
        drop(_second);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn stale_legacy_pid_is_recovered() {
        let path = temp_lock("stale");
        fs::write(
            &path,
            b"4294967295
",
        )
        .unwrap();
        let lock = InstanceLock::acquire(&path).unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .starts_with(FORMAT_MARKER));
        drop(lock);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn live_legacy_pid_is_not_stolen() {
        let path = temp_lock("live-legacy");
        fs::write(&path, format!("{}\n", std::process::id())).unwrap();
        assert!(InstanceLock::acquire(&path).is_err());
        fs::remove_file(path).unwrap();
    }
}
