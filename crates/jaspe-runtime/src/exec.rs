use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jaspe_utils::process::shell_command;

use crate::error::{RuntimeError, RuntimeResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputMode {
    #[default]
    Inherit,
    Capture,
}

#[derive(Debug, Clone)]
pub struct ProcessSpec {
    pub script: String,
    pub shell: Option<Vec<String>>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub output: OutputMode,
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct ProcessOutcome {
    pub code: Option<i32>,
    pub success: bool,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub duration: Duration,
}

impl ProcessOutcome {
    pub fn describe(&self) -> String {
        if self.timed_out {
            return "a timeout".to_string();
        }
        match self.code {
            Some(code) => format!("exit code {code}"),
            None => "a signal (interrupted)".to_string(),
        }
    }
}

fn reader<R: Read + Send + 'static>(source: Option<R>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut source) = source {
            let _ = source.read_to_end(&mut buffer);
        }
        String::from_utf8_lossy(&buffer).into_owned()
    })
}

pub fn run(spec: &ProcessSpec) -> RuntimeResult<ProcessOutcome> {
    let mut command: Command = shell_command(&spec.script, spec.shell.as_deref());
    command
        .current_dir(&spec.cwd)
        .envs(&spec.env)
        .stdin(Stdio::inherit());
    match spec.output {
        OutputMode::Inherit => {
            command.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        }
        OutputMode::Capture => {
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
    }

    let started = Instant::now();
    let mut child = command.spawn().map_err(|source| RuntimeError::Spawn {
        command: spec.script.clone(),
        source,
    })?;
    let stdout_reader = reader(child.stdout.take());
    let stderr_reader = reader(child.stderr.take());
    let pid = child.id();

    let mut timed_out = false;
    let status = match spec.timeout {
        None => child.wait(),
        Some(limit) => loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if started.elapsed() >= limit => {
                    timed_out = true;
                    kill_tree(pid);
                    let _ = child.kill();
                    break child.wait();
                }
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(err) => break Err(err),
            }
        },
    }
    .map_err(|source| RuntimeError::Spawn {
        command: spec.script.clone(),
        source,
    })?;

    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok(ProcessOutcome {
        code: status.code(),
        success: status.success() && !timed_out,
        timed_out,
        stdout,
        stderr,
        duration: started.elapsed(),
    })
}

fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("pkill")
            .args(["-TERM", "-P", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(script: &str) -> ProcessSpec {
        ProcessSpec {
            script: script.to_string(),
            shell: None,
            cwd: std::env::current_dir().unwrap(),
            env: BTreeMap::new(),
            output: OutputMode::Capture,
            timeout: None,
        }
    }

    #[test]
    fn captures_output_and_status() {
        let outcome = run(&spec("echo hello")).unwrap();
        assert!(outcome.success);
        assert!(outcome.stdout.contains("hello"));
        let failing = run(&spec("exit 3")).unwrap();
        assert!(!failing.success);
        assert_eq!(failing.code, Some(3));
    }

    #[test]
    fn passes_environment() {
        let mut process = spec(if cfg!(windows) {
            "echo %JASPE_TEST_VAR%"
        } else {
            "echo $JASPE_TEST_VAR"
        });
        process
            .env
            .insert("JASPE_TEST_VAR".into(), "from-jaspe".into());
        assert!(run(&process).unwrap().stdout.contains("from-jaspe"));
    }

    #[test]
    fn enforces_timeouts() {
        let mut process = spec(if cfg!(windows) {
            "ping -n 20 127.0.0.1 > nul"
        } else {
            "sleep 20"
        });
        process.timeout = Some(Duration::from_millis(300));
        let outcome = run(&process).unwrap();
        assert!(outcome.timed_out);
        assert!(!outcome.success);
        assert!(outcome.duration < Duration::from_secs(10));
    }
}
