//! Interpreter discovery uses a smaller budget than interactive execution.

use std::io;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(5);
const LIMIT: usize = 64 * 1024;

pub(super) fn output(command: &mut Command) -> io::Result<Output> {
    crate::process::output(command.stdin(Stdio::null()), TIMEOUT, LIMIT)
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
        let error = crate::process::output(
            command("hang").stdin(Stdio::null()),
            Duration::from_millis(200),
            LIMIT,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn output_is_limited_across_both_streams() {
        let error = output(&mut command("both")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_flooding_probe_is_stopped() {
        let error = crate::process::output(command("flood").stdin(Stdio::null()), TIMEOUT, 1024)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
