use crate::error::{CraftError, Result};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    pub fn combined(&self) -> String {
        let mut out = String::new();
        if !self.stdout.is_empty() {
            out.push_str(&self.stdout);
        }
        if !self.stderr.is_empty() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&self.stderr);
        }
        out
    }

    pub fn tail(&self, max_lines: usize) -> String {
        let combined = self.combined();
        let lines: Vec<&str> = combined.lines().collect();
        let start = lines.len().saturating_sub(max_lines);
        lines[start..].join("\n")
    }
}

pub struct CmdSpec<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    pub cwd: Option<&'a Path>,
    pub env: Option<&'a BTreeMap<String, String>>,
    pub clear_env: bool,
}

impl<'a> CmdSpec<'a> {
    pub fn new(program: &'a str) -> Self {
        Self {
            program,
            args: Vec::new(),
            cwd: None,
            env: None,
            clear_env: false,
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for a in args {
            self.args.push(a.into());
        }
        self
    }

    pub fn cwd(mut self, dir: &'a Path) -> Self {
        self.cwd = Some(dir);
        self
    }

    pub fn env(mut self, env: &'a BTreeMap<String, String>) -> Self {
        self.env = Some(env);
        self
    }

    pub fn display(&self) -> String {
        if self.args.is_empty() {
            self.program.to_string()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

pub fn run(spec: &CmdSpec<'_>) -> Result<CmdOutput> {
    let mut cmd = Command::new(spec.program);
    cmd.args(&spec.args);
    if spec.clear_env {
        cmd.env_clear();
    }
    if let Some(dir) = spec.cwd {
        cmd.current_dir(dir);
    }
    if let Some(env) = spec.env {
        cmd.envs(env);
    }

    let output = cmd.output().map_err(|e| CraftError::Command {
        cmd: spec.display(),
        status: "spawn error".to_string(),
        output: e.to_string(),
    })?;

    let cmd_out = CmdOutput {
        status_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };

    if !output.status.success() {
        let status = output
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal".to_string());
        return Err(CraftError::Command {
            cmd: spec.display(),
            status,
            output: cmd_out.tail(80),
        });
    }

    Ok(cmd_out)
}

/// Runs a command and returns its raw output without failing on non-zero exit codes.
pub fn run_allow_fail(spec: &CmdSpec<'_>) -> Result<CmdOutput> {
    let mut cmd = Command::new(spec.program);
    cmd.args(&spec.args);
    if spec.clear_env {
        cmd.env_clear();
    }
    if let Some(dir) = spec.cwd {
        cmd.current_dir(dir);
    }
    if let Some(env) = spec.env {
        cmd.envs(env);
    }

    let output = cmd.output().map_err(|e| CraftError::Command {
        cmd: spec.display(),
        status: "spawn error".to_string(),
        output: e.to_string(),
    })?;

    Ok(CmdOutput {
        status_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

pub fn tool_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}
