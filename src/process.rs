//! Bounded child output with owned pipes and termination on failure.

use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn output(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<Output> {
    let started = Instant::now();
    let mut child = Process(command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?);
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
            return Err(io::Error::new(io::ErrorKind::TimedOut, "process timed out"));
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
                    "process output exceeds its limit",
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
