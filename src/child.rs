//! Drain stdout while enforcing a deadline. Never retain Git/gh stderr, which
//! can contain credentials from a remote URL.
use anyhow::{Context, Result, ensure};
use std::{
    io::{self, Read},
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub struct Captured {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

pub fn capture(cmd: &mut Command, seconds: u64) -> Result<Captured> {
    bounded(cmd, Duration::from_secs(seconds), 64 * 1024 * 1024)
}

fn bounded(cmd: &mut Command, timeout: Duration, limit: usize) -> Result<Captured> {
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stream = child.stdout.take().context("missing stdout")?;
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let mut buf = [0; 16384];
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let result = (|| -> Result<ExitStatus> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "command timed out");
            // SAFETY: stream owns this descriptor for the entire loop.
            let ready = unsafe {
                libc::poll(
                    &mut fd,
                    1,
                    left.as_millis().clamp(1, i32::MAX as u128) as i32,
                )
            };
            if ready < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            ensure!(ready > 0, "command timed out");
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            ensure!(bytes.len() + n <= limit, "command output limit exceeded");
            bytes.extend_from_slice(&buf[..n]);
        }
        for _ in 0..32 {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            std::thread::yield_now();
        }
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            ensure!(
                Instant::now() < deadline,
                "command timed out after closing stdout"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    if result.is_err() {
        // The unreaped child leads its own group. Terminate inherited pipe
        // writers too, without signalling Woodbin's terminal process group.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    Ok(Captured {
        status: result?,
        stdout: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_output_and_timeout() {
        let mut cmd = Command::new("printf");
        cmd.arg("abcdef");
        assert!(bounded(&mut cmd, Duration::from_secs(1), 4).is_err());
        let start = Instant::now();
        let mut cmd = Command::new("sleep");
        cmd.arg("10");
        assert!(bounded(&mut cmd, Duration::from_millis(50), 32).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
