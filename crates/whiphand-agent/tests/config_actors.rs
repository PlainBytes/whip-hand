//! `configGet` and `configSet` with `actors`, through the real RPC path.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use whiphand_agent::frontend::SessionTimings;
use whiphand_agent::{Host, HostConfig};

// One test: it sets the process-wide WHIPHAND_CONFIG_HOME.
#[test]
fn config_set_keeps_unsent_actors_and_accepts_actor_pins() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(ws.join(".whiphand")).unwrap();
    // SAFETY: set before the host, and so any other thread, starts.
    unsafe { std::env::set_var("WHIPHAND_CONFIG_HOME", &home) };
    let file = ws.join(".whiphand/config.yaml");
    std::fs::write(&file, "actors:\n  reviewer:\n    runner: copilot\n").unwrap();

    let host = Host::start(HostConfig {
        app_state_path: dir.path().join("app-state.json"),
        timings: SessionTimings::default(),
    })
    .unwrap();
    let (tx, lines) = mpsc::channel::<Value>();
    let client = host.connect(Box::new(move |l| {
        let _ = tx.send(serde_json::from_str(&l).unwrap());
    }));
    let mut id = 0;
    let mut call = |method: &str, params: Value| -> Value {
        id += 1;
        client.send(json!({ "id": id, "method": method, "params": params }).to_string());
        loop {
            let m = lines
                .recv_timeout(Duration::from_secs(20))
                .expect("a response");
            if m["id"] == id {
                return m;
            }
        }
    };

    let got = call("configGet", json!({ "workdir": ws }));
    let mut config = got["result"]["config"].clone();
    let reviewer = json!({ "runner": "copilot" });
    assert_eq!(config["actors"]["reviewer"], reviewer);
    assert_eq!(
        got["result"]["project"]["config"]["actors"],
        json!({ "reviewer": reviewer })
    );

    // No `actors` sent: the file keeps its own.
    config.as_object_mut().unwrap().remove("actors");
    let set = call("configSet", json!({ "workdir": ws, "config": config }));
    assert_eq!(set["result"]["ok"], true, "{set}");
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(written, "actors:\n  reviewer:\n    runner: copilot\n");

    // A pin writes an actor equal to the one beneath.
    let resolved = call("configGet", json!({ "workdir": ws }))["result"]["config"].clone();
    let set = call(
        "configSet",
        json!({ "workdir": ws, "config": resolved, "explicitKeys": ["actors.planner"] }),
    );
    assert_eq!(set["result"]["ok"], true, "{set}");
    let after = call("configGet", json!({ "workdir": ws }));
    assert_eq!(
        after["result"]["project"]["config"]["actors"],
        json!({ "planner": { "runner": "claude", "model": "opus" }, "reviewer": reviewer })
    );

    let mut bad = resolved.clone();
    bad["actors"]["reviewer"] = json!({ "model": "opus" });
    let refused = call("configSet", json!({ "workdir": ws, "config": bad }));
    assert_eq!(
        refused["error"]["message"],
        "invalid params: config.actors.reviewer.runner: Invalid input: expected string, received undefined"
    );

    host.shutdown();
}
