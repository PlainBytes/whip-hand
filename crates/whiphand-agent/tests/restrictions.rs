//! `startRun` and `resumeRun` with `restrictions`: through the real RPC path
//! to what the engine records in the run's manifest.

use std::path::PathBuf;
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

    /// Waits for `job_id` to leave `running`, and answers with its run id.
    fn settle(&mut self, job_id: &Value) -> Value {
        loop {
            let m = self
                .lines
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|_| panic!("job {job_id} to settle"));
            if m["method"] == "runStateChanged"
                && m["params"]["jobId"] == *job_id
                && m["params"]["status"] != "running"
            {
                return m["params"]["runId"].clone();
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

/// A workspace whose `failing` workflow stops, so its run can be resumed.
fn workspace(dir: &tempfile::TempDir) -> PathBuf {
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(ws.join(".whiphand/workflows")).unwrap();
    std::fs::write(
        ws.join(".whiphand/config.yaml"),
        "runs:\n  auto_name: false\n",
    )
    .unwrap();
    std::fs::write(
        ws.join(".whiphand/workflows/failing.yaml"),
        "name: failing\nsteps:\n  - id: check\n    kind: command\n    run: \"exit 1\"\n    output: check.log\n",
    )
    .unwrap();
    ws
}

#[test]
fn restrictions_reach_the_run_and_a_bad_resume_creates_no_job() {
    let dir = tempfile::tempdir().unwrap();
    let ws = workspace(&dir).to_string_lossy().into_owned();
    let mut h = Harness::new(dir);
    let all = json!({ "mode": "all" });

    let m = h.call(
        "startRun",
        json!({
            "workdir": ws, "workflow": "failing",
            "restrictions": { "workflow": { "mcp": all } },
        }),
    );
    assert!(m["error"].is_null(), "{m}");
    let run_id = h.settle(&m["result"]["jobId"].clone());
    let run = h.call("getRun", json!({ "workdir": ws, "runId": run_id }));
    assert_eq!(
        run["result"]["restrictionOverrides"],
        json!({ "workflow": { "mcp": all } }),
        "{run}"
    );

    let jobs = h.call("listJobs", json!({}))["result"].clone();
    for (restrictions, problem) in [
        (
            json!({ "steps": { "nope": { "mcp": all } } }),
            "step 'nope': mcp: the workflow has no such step",
        ),
        (
            json!({ "workflow": { "mcp": { "mode": "allow" } } }),
            "restrictions.workflow.mcp: `allow` needs `names`",
        ),
    ] {
        let m = h.call(
            "resumeRun",
            json!({ "workdir": ws, "runId": run_id, "restrictions": restrictions }),
        );
        assert_eq!(m["error"]["message"], problem, "{m}");
    }
    assert_eq!(h.call("listJobs", json!({}))["result"], jobs);

    let m = h.call(
        "resumeRun",
        json!({
            "workdir": ws, "runId": run_id,
            "restrictions": { "workflow": { "plugins": all } },
        }),
    );
    assert!(m["error"].is_null(), "{m}");
    h.settle(&m["result"]["jobId"].clone());
    let run = h.call("getRun", json!({ "workdir": ws, "runId": run_id }));
    assert_eq!(
        run["result"]["restrictionOverrides"],
        json!({ "workflow": { "mcp": all, "plugins": all } }),
        "{run}"
    );
}

#[test]
fn get_run_workflow_serves_the_runs_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let ws_path = workspace(&dir);
    let ws = ws_path.to_string_lossy().into_owned();
    let mut h = Harness::new(dir);

    let m = h.call(
        "startRun",
        json!({
            "workdir": ws, "workflow": "failing",
            "restrictions": { "workflow": { "mcp": { "mode": "allow", "names": ["gh"] } } },
        }),
    );
    assert!(m["error"].is_null(), "{m}");
    let run_id = h.settle(&m["result"]["jobId"].clone());
    // The workspace's file changing does not change what the run serves.
    std::fs::remove_file(ws_path.join(".whiphand/workflows/failing.yaml")).unwrap();
    let params = json!({ "workdir": ws, "runId": run_id });

    let m = h.call("getRunWorkflow", params.clone());
    assert_eq!(m["result"]["name"], "failing", "{m}");
    assert_eq!(m["result"]["steps"][0]["id"], "check", "{m}");
    assert_eq!(m["result"]["mcp"], json!({ "allow": ["gh"] }), "{m}");

    let run = h.call("getRun", params.clone());
    let snapshot = PathBuf::from(run["result"]["runDir"].as_str().unwrap()).join("workflow.yaml");
    let error = |m: &Value| {
        m["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };

    std::fs::write(&snapshot, "name: [").unwrap();
    let m = h.call("getRunWorkflow", params.clone());
    assert!(error(&m).contains("snapshot that does not parse"), "{m}");

    std::fs::remove_file(&snapshot).unwrap();
    let m = h.call("getRunWorkflow", params);
    assert!(error(&m).contains("no readable workflow snapshot"), "{m}");

    let m = h.call("getRunWorkflow", json!({ "workdir": ws, "runId": "nope" }));
    assert_eq!(error(&m), "unknown run 'nope'", "{m}");
}
