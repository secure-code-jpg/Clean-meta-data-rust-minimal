// SPDX-License-Identifier: GPL-3.0-only
//! One disposable process for the selected file. No helper during discovery or batch writes.
use crate::{formats, plain};
use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const WORKER: &str = "--preview-worker";
const MAX_REPLY: usize = 96 * 1024;

pub struct Preview {
    pub format: String,
    pub blocks: usize,
    pub truncated: bool,
    pub rows: Vec<(String, String)>,
}

fn limit(resource: Resource, cap: u64) -> io::Result<()> {
    let bound = Some(getrlimit(resource).current.unwrap_or(cap).min(cap));
    setrlimit(
        resource,
        Rlimit {
            current: bound,
            maximum: bound,
        },
    )?;
    Ok(())
}

// Install before reading any input bytes. Only anonymous, non-executable
// mappings, allocator/runtime operations and the two specified FDs are needed.
fn restrict(input: &File, output: &File) -> io::Result<()> {
    limit(Resource::Core, 0)?;
    limit(Resource::As, 512 * 1024 * 1024)?;
    limit(Resource::Cpu, 10)?;
    use libc::*;
    use SeccompCmpOp::{Eq, MaskedEq};
    let mut rules = std::collections::BTreeMap::new();
    for syscall in [
        SYS_brk,
        SYS_munmap,
        SYS_mremap,
        SYS_madvise,
        SYS_futex,
        SYS_getrandom,
        SYS_clock_gettime,
        SYS_rt_sigreturn,
        SYS_rt_sigprocmask,
        SYS_sigaltstack,
        SYS_close,
        SYS_exit,
        SYS_exit_group,
    ] {
        rules.insert(syscall, vec![]);
    }
    let condition = |index, op, value| {
        SeccompCondition::new(index, SeccompCmpArgLen::Dword, op, value).map_err(io::Error::other)
    };
    let rule = |conditions| SeccompRule::new(conditions).map_err(io::Error::other);
    for (syscall, fd) in [(SYS_read, input), (SYS_lseek, input), (SYS_write, output)] {
        rules.insert(
            syscall,
            vec![rule(vec![condition(0, Eq, fd.as_raw_fd() as u64)?])?],
        );
    }
    rules.insert(
        SYS_mmap,
        vec![rule(vec![
            condition(2, MaskedEq(PROT_EXEC as u64), 0)?,
            condition(3, MaskedEq(MAP_ANONYMOUS as u64), MAP_ANONYMOUS as u64)?,
        ])?],
    );
    let filter: BpfProgram = SeccompFilter::new(
        rules,
        SeccompAction::Errno(EPERM as u32),
        SeccompAction::Allow,
        std::env::consts::ARCH
            .try_into()
            .map_err(io::Error::other)?,
    )
    .map_err(io::Error::other)?
    .try_into()
    .map_err(io::Error::other)?;
    seccompiler::apply_filter(&filter).map_err(io::Error::other)
}

pub fn worker() -> io::Result<()> {
    let policy = match std::env::args_os().nth(2) {
        None => formats::Policy::default(),
        Some(arg) => formats::Policy::from_bits(
            arg.to_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(invalid)?,
        )?,
    };
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let mut output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let meta = input.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("Expected a regular file."));
    }
    let size = meta.len().clamp(4096, 64 * 1024) as usize;
    restrict(&input, &output)?;
    let mut reader = BufReader::with_capacity(size, input);
    let report = match formats::inspect_with(&mut reader, policy) {
        Ok(report) => report,
        Err(error) => return writeln!(output, "!{}", plain(&error.to_string())),
    };
    if report.excluded {
        return writeln!(
            output,
            "{}\n0\nfalse\nCleanup options\nExcluded from this batch.",
            report.format
        );
    }
    // Each field is a single line. Buffer the short reply into one write.
    let mut data = Vec::new();
    writeln!(
        data,
        "{}\n{}\n{}",
        report.format, report.blocks, report.truncated
    )?;
    for (name, value) in report.rows {
        writeln!(data, "{name}\n{value}")?;
    }
    output.write_all(&data)
}

fn invalid() -> io::Error {
    io::Error::other("Preview failed or exceeded its resource limits.")
}

// Treat worker replies as untrusted even if the process exited successfully.
fn decode(bytes: &[u8]) -> io::Result<Preview> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if let Some(message) = text.strip_prefix('!') {
        return Err(io::Error::other(plain(message.trim_end())));
    }
    let mut lines = text.strip_suffix('\n').ok_or_else(invalid)?.split('\n');
    let format = plain(lines.next().ok_or_else(invalid)?);
    if format.trim().is_empty() {
        return Err(invalid());
    }
    let blocks = lines
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    let truncated = lines
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    let mut rows = Vec::new();
    while let Some(key) = lines.next() {
        if rows.len() == 48 {
            return Err(invalid());
        }
        rows.push((plain(key), plain(lines.next().ok_or_else(invalid)?)));
    }
    Ok(Preview {
        format,
        blocks,
        truncated,
        rows,
    })
}

fn receive(mut stream: UnixStream, child: &mut Child, stop: &AtomicBool) -> io::Result<Preview> {
    let started = Instant::now();
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelled."));
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err(invalid());
        }
        match stream.read(&mut buf) {
            Ok(0) => match child.try_wait()? {
                Some(status) if status.success() => return decode(&bytes),
                Some(_) => return Err(invalid()),
                None => std::thread::sleep(Duration::from_millis(1)),
            },
            Ok(n) if bytes.len() + n <= MAX_REPLY => bytes.extend_from_slice(&buf[..n]),
            Ok(_) => return Err(invalid()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn read(
    program: &Path,
    file: &File,
    stop: &AtomicBool,
    policy: formats::Policy,
) -> io::Result<Preview> {
    let (rx, tx) = UnixStream::pair()?;
    rx.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut child = Command::new(program)
        .arg(WORKER)
        .arg(policy.bits().to_string())
        .env_clear()
        .stdin(file.try_clone()?)
        .stdout(OwnedFd::from(tx))
        .stderr(Stdio::null())
        .spawn()?;
    let result = receive(rx, &mut child, stop);
    if result.is_err() {
        let _ = child.kill();
    }
    child.wait()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_incomplete_and_excessive_replies_and_neutralize_controls() {
        assert!(decode(b"PGM\n0\nfalse\nkey\n").is_err());
        assert!(decode(b"PGM\n0\nfalse\n\xff\ntext\n").is_err());
        let too_many = format!("PGM\n49\nfalse\n{}", "key\ntext\n".repeat(49));
        assert!(decode(too_many.as_bytes()).is_err());
        let text = format!("P\u{202e}M\n1\ntrue\nkey\t\n{}\n", "a".repeat(1000));
        let reply = decode(text.as_bytes()).unwrap();
        assert_eq!(reply.format, "P M");
        assert_eq!(reply.rows, [("key ".into(), "a".repeat(240))]);
    }

    #[test]
    fn preview_filter_denies_open_and_socket_creation() {
        // Resource limits are process-wide. Only install them in the child.
        const CHILD: &str = "PLAIN_CLEAN_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let input = File::open("/dev/null").unwrap();
            let output = File::create("/dev/null").unwrap();
            restrict(&input, &output).unwrap();
            assert_eq!(
                File::open("/dev/null").unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                UnixStream::pair().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            std::process::exit(0);
        }
        let status = Command::new("/proc/self/exe")
            .args([
                "--exact",
                "preview::tests::preview_filter_denies_open_and_socket_creation",
            ])
            .env(CHILD, "yes")
            .status()
            .unwrap();
        assert!(status.success());
    }
}
