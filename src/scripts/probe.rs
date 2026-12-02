//! Bounded interpreter discovery, independent of user script execution.

use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
const LIMIT: usize = 64 * 1024;

struct Probe(Child);

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn output(command: &mut Command) -> io::Result<Output> {
    capture(command, TIMEOUT, LIMIT)
}

fn capture(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<Output> {
    let started = Instant::now();
    let mut child =
        Probe(command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?);
    let mut stdout = child.0.stdout.take().expect("stdout was piped");
    let mut stderr = child.0.stderr.take().expect("stderr was piped");
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        for fd in [stdout.as_raw_fd(), stderr.as_raw_fd()] {
            // SAFETY: these pipe descriptors remain owned by stdout and stderr.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            // SAFETY: F_SETFL changes flags on a live descriptor and takes an integer argument.
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut status = None;
    let mut buffer = [0u8; 4096];
    loop {
        if started.elapsed() >= timeout {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "interpreter probe timed out"));
        }
        status = status.or(child.0.try_wait()?);
        let mut progress = false;
        let mut remaining = limit.saturating_sub(out.len() + err.len());
        for (pipe, bytes) in [(&mut stdout as &mut dyn Pipe, &mut out), (&mut stderr, &mut err)] {
            let capacity = buffer.len().min(remaining.saturating_add(1));
            let count = match pipe.available(&mut buffer[..capacity]) {
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if count > remaining {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "interpreter probe output exceeds its limit",
                ));
            }
            bytes.extend_from_slice(&buffer[..count]);
            remaining -= count;
            progress |= count != 0;
        }
        if !progress {
            if let Some(status) = status {
                return Ok(Output { status, stdout: out, stderr: err });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

trait Pipe: Read {
    fn available(&mut self, buffer: &mut [u8]) -> io::Result<usize>;
}

#[cfg(unix)]
impl<T: Read> Pipe for T {
    fn available(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.read(buffer)
    }
}

#[cfg(windows)]
impl<T: Read + std::os::windows::io::AsRawHandle> Pipe for T {
    fn available(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        use windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let mut available = 0;
        // SAFETY: self owns a live pipe handle; only the available-byte count is requested.
        if unsafe {
            PeekNamedPipe(
                self.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                Ok(0)
            } else {
                Err(error)
            };
        }
        let count = buffer.len().min(available as usize);
        if count == 0 { Ok(0) } else { self.read(&mut buffer[..count]) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn command(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "scripts::probe::tests::probe_child", "--nocapture"]);
        command.env("TUCKIN_PROBE_TEST", mode);
        command
    }

    #[test]
    fn probe_child() {
        match std::env::var("TUCKIN_PROBE_TEST").as_deref() {
            Ok("hang") => loop {
                std::thread::park()
            },
            Ok("flood") => loop {
                std::io::stdout().write_all(&[b'x'; 4096]).unwrap();
                std::io::stderr().write_all(&[b'y'; 4096]).unwrap();
            },
            Ok("version") => {
                println!("Python 3.14");
                eprintln!("probe stderr");
            }
            Ok("both") => {
                std::io::stdout().write_all(&[b'x'; 40 * 1024]).unwrap();
                std::io::stderr().write_all(&[b'y'; 40 * 1024]).unwrap();
            }
            _ => {}
        }
    }

    #[test]
    fn both_streams_are_captured() {
        let output = output(&mut command("version")).unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("Python 3.14"));
        assert!(String::from_utf8_lossy(&output.stderr).contains("probe stderr"));
    }

    #[test]
    fn a_nonterminating_probe_is_stopped() {
        let error = capture(&mut command("hang"), Duration::from_millis(200), LIMIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn output_is_limited_across_both_streams() {
        let error = output(&mut command("both")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_flooding_probe_is_stopped() {
        let error = capture(&mut command("flood"), TIMEOUT, 1024).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
