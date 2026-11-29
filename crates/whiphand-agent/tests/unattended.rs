//! `startRun` with `yes`: the desktop's `whiphand run --yes`. A gate inside
//! a `stages` step without an explicit default refuses the run before any
//! job exists, through the real RPC path.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use whiphand_agent::frontend::SessionTimings;
use whiphand_agent::{Client, ClientKind, Host, HostConfig};

struct Harness {
    _dir: tempfile::TempDir,
    host: Option<Host>,
    client: Client,
    lines: mpsc::Receiver<Value>,
    next_id: u64,
}

impl Harness {
    fn new(dir: tempfile::TempDir) -> Harness {
        let host = Host::start(HostConfig {
            app_state_path: dir.path().join("app-state.json"),
            remote_config_path: dir.path().join("remote-access.json"),
            web_root: None,
            timings: SessionTimings::default(),
            remote: false,
        })
        .unwrap();
        let (tx, lines) = mpsc::channel();
        let client = host.connect(
            ClientKind::Desktop,
            Box::new(move |l| {
                let _ = tx.send(serde_json::from_str(&l).unwrap());
            }),
        );
        Harness {
            _dir: dir,
            host: Some(host),
            client,
            lines,
            next_id: 0,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.client
            .send(json!({ "id": id, "method": method, "params": params }).to_string());
        loop {
            let m = self
                .lines
                .recv_timeout(Duration::from_secs(20))
                .expect("a response");
            if m["id"] == id {
                return m;
            }
        }
    }

    /// Waits for `job_id` to leave `running`, so shutdown finds it settled.
    fn settle(&mut self, job_id: &Value) {
        loop {
            let m = self
                .lines
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|_| panic!("job {job_id} to settle"));
            if m["method"] == "runStateChanged"
                && m["params"]["jobId"] == *job_id
                && m["params"]["status"] != "running"
            {
                return;
            }
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }
}

/// A workspace whose `staged` workflow has one approval gate inside a
/// `stages` step, with `gate_default` as its `default:` line (or none).
fn staged_workspace(base: &Path, gate_default: &str) -> PathBuf {
    let ws = base.join("ws");
    std::fs::create_dir_all(ws.join(".whiphand/workflows")).unwrap();
    std::fs::write(
        ws.join(".whiphand/config.yaml"),
        "runs:\n  auto_name: false\n",
    )
    .unwrap();
    std::fs::write(
        ws.join(".whiphand/workflows/staged.yaml"),
        format!(
            "name: staged\nsteps:\n  - id: build\n    kind: stages\n    items: \"plans/*.md\"\n    steps:\n      - id: implement\n        kind: command\n        run: \"true\"\n        output: report.log\n      - id: accept\n        kind: approval\n        title: \"Ship it?\"\n        instructions: \"Look.\"\n{gate_default}\n"
        ),
    )
    .unwrap();
    ws
}

#[test]
fn yes_refuses_a_stage_gate_without_a_default_and_creates_no_job() {
    let dir = tempfile::tempdir().unwrap();
    let ws = staged_workspace(dir.path(), "");
    let mut h = Harness::new(dir);
    let m = h.call(
        "startRun",
        json!({ "workdir": ws.to_string_lossy(), "workflow": "staged", "yes": true }),
    );
    let message = m["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("{m}"));
    assert_eq!(
        message,
        "--yes refuses to run: 1 gate(s) inside a stages step have no explicit default\n  \
         - step 'accept': a gate inside stages step 'build' must set an explicit 'default' to run under --yes\n  \
         fix: add 'default: continue' (or 'default: abort') to each gate listed above"
    );
    let jobs = h.call("listJobs", json!({}));
    assert_eq!(jobs["result"], json!([]), "{jobs}");
}

#[test]
fn yes_accepts_a_stage_gate_with_an_explicit_default() {
    let dir = tempfile::tempdir().unwrap();
    let ws = staged_workspace(dir.path(), "        default: continue");
    let mut h = Harness::new(dir);
    let m = h.call(
        "startRun",
        json!({ "workdir": ws.to_string_lossy(), "workflow": "staged", "yes": true }),
    );
    assert!(m["error"].is_null(), "{m}");
    let job = m["result"]["jobId"].clone();
    assert!(job.is_string(), "{m}");
    h.settle(&job);
}

#[test]
fn without_yes_a_gate_without_a_default_still_starts() {
    let dir = tempfile::tempdir().unwrap();
    let ws = staged_workspace(dir.path(), "");
    let mut h = Harness::new(dir);
    let m = h.call(
        "startRun",
        json!({ "workdir": ws.to_string_lossy(), "workflow": "staged" }),
    );
    assert!(m["error"].is_null(), "{m}");
    h.settle(&m["result"]["jobId"].clone());
}
