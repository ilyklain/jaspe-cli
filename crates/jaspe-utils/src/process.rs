use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub fn find_executable(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

pub fn program(name: &str) -> Command {
    match find_executable(name) {
        Some(path) => Command::new(path),
        None => Command::new(name),
    }
}

pub fn shell_command(script: &str, shell: Option<&[String]>) -> Command {
    if let Some((program_name, args)) = shell.and_then(|s| s.split_first()) {
        let mut command = program(program_name);
        command.args(args).arg(script);
        return command;
    }
    platform_shell(script)
}

#[cfg(windows)]
fn platform_shell(script: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
    let mut command = Command::new(comspec);
    command.arg("/D").arg("/S").arg("/C");
    command.raw_arg(format!("\"{script}\""));
    command
}

#[cfg(not(windows))]
fn platform_shell(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script);
    command
}

pub fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c))
    {
        return arg.to_string();
    }
    if cfg!(windows) {
        format!("\"{}\"", arg.replace('"', "\"\""))
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

pub fn join_args<I, S>(args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .map(|a| shell_quote(a.as_ref()))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone)]
pub struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl CapturedOutput {
    pub fn success(&self) -> bool {
        !self.timed_out && self.status.success()
    }
}

pub fn capture_with_timeout(mut command: Command, timeout: Duration) -> io::Result<CapturedOutput> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let stdout_reader = spawn_reader(child.stdout.take());
    let stderr_reader = spawn_reader(child.stderr.take());
    let (status, timed_out) = wait_with_timeout(&mut child, timeout)?;
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
        timed_out,
    })
}

fn spawn_reader<R: Read + Send + 'static>(source: Option<R>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut reader) = source
            && reader.read_to_end(&mut buffer).is_err()
        {
            return String::new();
        }
        String::from_utf8_lossy(&buffer).into_owned()
    })
}

pub fn wait_with_timeout(child: &mut Child, timeout: Duration) -> io::Result<(ExitStatus, bool)> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status, false));
        }
        if start.elapsed() >= timeout {
            child.kill()?;
            let status = child.wait()?;
            return Ok((status, true));
        }
        thread::sleep(Duration::from_millis(15));
    }
}

pub fn tool_version<S: AsRef<OsStr>>(name: &str, args: &[S]) -> Option<String> {
    let path = find_executable(name)?;
    let mut command = Command::new(path);
    command.args(args);
    let output = capture_with_timeout(command, Duration::from_secs(10)).ok()?;
    if !output.success() {
        return None;
    }
    let text = if output.stdout.trim().is_empty() {
        output.stderr
    } else {
        output.stdout
    };
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

pub fn extract_version(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(|token| token.trim_start_matches('v'))
        .find(|token| {
            let mut parts = token.split('.');
            parts
                .next()
                .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                && parts
                    .next()
                    .is_some_and(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))
        })
        .map(|token| {
            token
                .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_string()
        })
}

pub fn describe_status(status: &ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => "terminated by a signal".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_versions() {
        assert_eq!(extract_version("v20.11.1").as_deref(), Some("20.11.1"));
        assert_eq!(
            extract_version("cargo 1.100.1 (3acc79c0c 2026-11-05)").as_deref(),
            Some("1.100.1")
        );
        assert_eq!(
            extract_version("git version 2.47.1.windows.1").as_deref(),
            Some("2.47.1.windows.1")
        );
        assert_eq!(extract_version("Python 3.12.4").as_deref(), Some("3.12.4"));
        assert_eq!(
            extract_version("Docker version 27.3.1, build ce12230").as_deref(),
            Some("27.3.1")
        );
        assert_eq!(extract_version("no version"), None);
    }

    #[test]
    fn quoting_leaves_simple_args() {
        assert_eq!(shell_quote("--watch"), "--watch");
        assert_ne!(shell_quote("two words"), "two words");
    }

    #[test]
    fn shell_runs_commands() {
        let command = shell_command("echo jaspe", None);
        let output = capture_with_timeout(command, Duration::from_secs(10)).unwrap();
        assert!(output.success());
        assert!(output.stdout.contains("jaspe"));
    }
}
