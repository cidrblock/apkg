//! Putting a downloaded binary in place of the running one.

use std::io::Write;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use semver::Version;

/// Write `binary` next to `exe`, check it runs and reports `expected`, then
/// atomically replace the running executable with it.
pub fn install(binary: &[u8], exe: &Path, expected: &Version) -> Result<()> {
    let dir = exe
        .parent()
        .with_context(|| format!("{} has no parent directory", exe.display()))?;
    // Same directory, so the final rename cannot cross filesystems.
    let mut tmp = tempfile::Builder::new()
        .prefix(".apkg-update-")
        .tempfile_in(dir)
        .map_err(|e| not_writable(dir, e))?;
    tmp.write_all(binary)?;
    tmp.flush()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755))?;
    }
    // Close the write handle before exec (Linux refuses to run a file open
    // for writing: ETXTBSY); the path stays and is removed on drop.
    let tmp = tmp.into_temp_path();
    check_version(&tmp, expected)?;
    self_replace::self_replace(&tmp)
        .map_err(|e| not_writable(dir, e))
        .with_context(|| format!("replacing {}", exe.display()))?;
    Ok(())
}

fn not_writable(dir: &Path, e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        anyhow::anyhow!(
            "{} is not writable; rerun with permission to write there (e.g. sudo apkg self-update)",
            dir.display()
        )
    } else {
        anyhow::Error::new(e).context(format!("writing to {}", dir.display()))
    }
}

/// Run `bin --version` and require `apkg <expected>`.
fn check_version(bin: &Path, expected: &Version) -> Result<()> {
    let out = run_version(bin).context("running the downloaded apkg")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let reported = text.split_whitespace().nth(1).unwrap_or_default();
    if !out.status.success() || reported != expected.to_string() {
        bail!(
            "the downloaded apkg did not report version {expected} (got {:?}); not installing it",
            text.trim()
        );
    }
    Ok(())
}

/// `bin --version`, retrying briefly on ETXTBSY: a process forked elsewhere
/// in this program at the moment the file was still open for writing keeps
/// that descriptor until it execs, and Linux refuses to run the file until
/// then.
fn run_version(bin: &Path) -> std::io::Result<std::process::Output> {
    let mut tries = 0;
    loop {
        match Command::new(bin).arg("--version").output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => return other,
        }
    }
}
