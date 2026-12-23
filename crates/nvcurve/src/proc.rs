//! Child-process execution with a hard timeout and bounded output capture.

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 64 * 1024;

pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub enum RunError {
    NotFound,
    Spawn(std::io::Error),
    Timeout,
}

fn make_nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Bounded reap: nvidia-smi on a dGPU that fell off the bus sits in D state and ignores
/// SIGKILL; an unbounded wait() would hang the whole helper.
fn kill_reap(child: &mut Child) {
    let _ = child.kill();
    for _ in 0..50 { if !matches!(child.try_wait(), Ok(None)) { break; } std::thread::sleep(Duration::from_millis(20)); }
}

/// Drain a bounded batch so a busy stream cannot starve the other stream or the timeout check. Beyond
/// MAX_OUTPUT the bytes are read and dropped, so the child never blocks on a full pipe.
fn drain(pipe: &mut Option<impl Read>, out: &mut Vec<u8>) -> bool {
    let Some(reader) = pipe.as_mut() else { return false };
    let mut chunk = [0u8; 4096];
    for _ in 0..16 {
        match reader.read(&mut chunk) {
            Ok(0) => { *pipe = None; return false; }
            Ok(n) => {
                let room = MAX_OUTPUT.saturating_sub(out.len());
                out.extend_from_slice(&chunk[..n.min(room)]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return false,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => { *pipe = None; return false; }
        }
    }
    true
}

fn wait_for_output(stdout: Option<&impl AsRawFd>, stderr: Option<&impl AsRawFd>, remaining: Duration) {
    let mut fds = [
        libc::pollfd { fd: stdout.map_or(-1, AsRawFd::as_raw_fd), events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: stderr.map_or(-1, AsRawFd::as_raw_fd), events: libc::POLLIN, revents: 0 },
    ];
    // Wake periodically to observe child exit even if a descendant still owns a pipe.
    let delay = remaining.as_millis().clamp(1, 20) as libc::c_int;
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, delay); }
}

/// Runs `bin args...` with a minimal fixed environment. Never uses a shell.
pub fn run(bin: &str, args: &[String], timeout: Duration) -> Result<Output, RunError> {
    let mut child = Command::new(bin)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| if e.kind() == io::ErrorKind::NotFound { RunError::NotFound } else { RunError::Spawn(e) })?;
    let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
    let setup = make_nonblocking(stdout.as_ref().expect("stdout was piped"))
        .and_then(|()| make_nonblocking(stderr.as_ref().expect("stderr was piped")));
    if let Err(e) = setup {
        kill_reap(&mut child);
        return Err(RunError::Spawn(e));
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let start = Instant::now();
    let status = loop {
        let busy = drain(&mut stdout, &mut out) | drain(&mut stderr, &mut err);
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() >= timeout => { kill_reap(&mut child); return Err(RunError::Timeout); }
            Ok(None) if !busy => wait_for_output(stdout.as_ref(), stderr.as_ref(), timeout.saturating_sub(start.elapsed())),
            Ok(None) => {}
            Err(e) => { kill_reap(&mut child); return Err(RunError::Spawn(e)); }
        }
    };
    // Descendants can keep descriptors open after the direct child exits: wait for the rest only briefly.
    let deadline = Instant::now() + Duration::from_millis(500);
    while (stdout.is_some() || stderr.is_some()) && Instant::now() < deadline {
        let busy = drain(&mut stdout, &mut out) | drain(&mut stderr, &mut err);
        if !busy && (stdout.is_some() || stderr.is_some()) {
            wait_for_output(stdout.as_ref(), stderr.as_ref(), deadline.saturating_duration_since(Instant::now()));
        }
    }
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    Ok(Output { code: status.code(), stdout: text(&out), stderr: text(&err) })
}

/// First existing candidate that is root-owned, executable, not setuid and not
/// group/world-writable — and the same for every directory above the real path.
/// A user-owned directory would let the caller swap the binary after this check.
pub fn find_trusted(candidates: &[&'static str]) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    candidates.iter().copied().find(|p| {
        let Ok(real) = std::fs::canonicalize(p) else { return false };
        let Ok(md) = std::fs::metadata(&real) else { return false };
        if !md.is_file() || md.uid() != 0 || md.mode() & 0o6022 != 0 || md.mode() & 0o111 == 0 {
            return false;
        }
        let mut dir = real.parent();
        while let Some(d) = dir {
            match std::fs::metadata(d) {
                Ok(m) if m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0 => {}
                _ => return false,
            }
            dir = d.parent();
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A tool that exits while one of its own children still holds the output pipe: the result (and what it
    /// printed) must come back at once, not when that child lets go of the pipe.
    #[test]
    fn exit_is_not_held_up_by_an_inherited_pipe() {
        let t = Instant::now();
        let args = ["-c".to_owned(), "sleep 5 & echo hi; exit 3".to_owned()];
        let Ok(o) = run("/bin/sh", &args, Duration::from_secs(10)) else { panic!("sh did not run") };
        assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());
        assert_eq!(o.code, Some(3));
        assert_eq!(o.stdout, "hi");
    }
    #[test]
    fn inherited_stdout_is_closed_when_run_returns() {
        let args = ["-c".to_owned(), "sleep 5 & readlink /proc/$$/fd/1".to_owned()];
        let Ok(o) = run("/bin/sh", &args, Duration::from_secs(10)) else { panic!("sh did not run") };
        assert!(o.stdout.starts_with("pipe:["), "unexpected link: {}", o.stdout);
        let pipe = std::path::Path::new(&o.stdout);
        assert!(!std::fs::read_dir("/proc/self/fd").unwrap().flatten()
            .any(|entry| std::fs::read_link(entry.path()).is_ok_and(|target| target == pipe)));
    }

    #[test]
    fn busy_pipes_are_drained_with_bounded_capture() {
        let args = ["-c".to_owned(), "head -c 200000 /dev/zero; head -c 200000 /dev/zero >&2".to_owned()];
        let Ok(o) = run("/bin/sh", &args, Duration::from_secs(10)) else { panic!("sh did not run") };
        assert_eq!(o.code, Some(0));
        assert_eq!(o.stdout.len(), MAX_OUTPUT);
        assert_eq!(o.stderr.len(), MAX_OUTPUT);
    }
}
