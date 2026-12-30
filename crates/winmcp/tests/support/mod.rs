// each test binary uses a different part of this
#![allow(dead_code)]

use std::process::{Child, Command};

use serde_json::Value;

pub mod inproc;
pub mod testwin;

/// Keep in step with the smoke-test line in AGENTS.md.
pub const INSPECTOR: &str = "@modelcontextprotocol/inspector@2.21.0";

pub const WINMCP: &str = env!("CARGO_BIN_EXE_winmcp");

/// Inspector exit code for "the server said no": a tool error, an unknown
/// tool or a JSON-RPC error.
pub const SERVER_SAID_NO: i32 = 5;

pub struct Run {
    pub code: i32,
    /// stdout as JSON, Null when it was empty
    pub out: Value,
    pub err: String,
}

impl Run {
    /// The machine-readable reason, from the one-line envelope the Inspector
    /// writes last on stderr.
    pub fn error_code(&self) -> Option<String> {
        let last = self.err.lines().rev().find(|l| l.starts_with('{'))?;
        let v: Value = serde_json::from_str(last).ok()?;
        v["error"]["code"].as_str().map(str::to_owned)
    }

    pub fn context(&self) -> String {
        let tail: Vec<_> = self.err.lines().rev().take(5).collect();
        format!(
            "exit {}\nstdout: {}\nstderr (last lines, newest first):\n{}",
            self.code,
            self.out,
            tail.join("\n")
        )
    }
}

/// Runs the pinned Inspector CLI against the winmcp binary that cargo just
/// built, with `--format json`.
pub fn inspector(args: &[&str]) -> Run {
    let npx =
        which::which("npx").expect("Node 24 is needed for the Inspector tests (npx not found)");
    let out = Command::new(npx)
        .args(["--yes", INSPECTOR, "--cli", WINMCP])
        .args(args)
        .args(["--format", "json"])
        .output()
        .expect("failed to run the Inspector");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed = if stdout.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"))
    };
    Run {
        code: out.status.code().unwrap_or(-1),
        out: parsed,
        err: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Foreground tests act on the real desktop, so they only run when the person
/// said yes to them.
pub fn require_approval() {
    if std::env::var("WINMCP_FOREGROUND").as_deref() != Ok("1") {
        panic!(
            "this test acts on the real desktop and needs approval. \
             Run it with `uv run tools/itest.py`."
        );
    }
}

/// Kills the child on drop, so a failed assertion never leaves a window open.
pub struct KillOnDrop(pub Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
