//! Remote access is gone: an agent started over an old, enabled
//! `remote-access.json` answers as usual, offers none of its methods, binds
//! nothing, and leaves the file as it found it.

use std::sync::mpsc;
use std::time::Duration;

use whiphand_agent::{ClientKind, Host, HostConfig};

const WAIT: Duration = Duration::from_secs(20);

#[test]
fn an_old_remote_access_config_opens_no_port_and_stays_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let app_state = dir.path().join("app-state.json");
    // Where the desktop kept it: beside the app state.
    let remote_config = dir.path().join("remote-access.json");
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = format!(
        r#"{{"schemaVersion":1,"enabled":true,"port":{port},"token":"{}"}}"#,
        "t".repeat(43)
    );
    std::fs::write(&remote_config, &config).unwrap();
    // The only test in this binary, so no other thread reads the environment.
    unsafe {
        std::env::set_var("WHIPHAND_APP_STATE_FILE", &app_state);
        std::env::set_var("WHIPHAND_REMOTE_CONFIG_FILE", &remote_config);
    }

    let host = Host::start(HostConfig::from_env()).unwrap();
    let (tx, rx) = mpsc::channel();
    let client = host.connect(
        ClientKind::Desktop,
        Box::new(move |line| {
            let _ = tx.send(line);
        }),
    );

    client.send(r#"{"id":1,"method":"hello","params":{}}"#.into());
    let hello = rx.recv_timeout(WAIT).unwrap();
    assert!(hello.starts_with(r#"{"id":1,"result":"#), "{hello}");

    client.send(r#"{"id":2,"method":"remoteAccessGet","params":{}}"#.into());
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        r#"{"id":2,"error":{"code":-32601,"message":"method not found: remoteAccessGet"}}"#
    );

    std::net::TcpListener::bind(("0.0.0.0", port)).expect("the configured port is free");

    drop(client);
    host.shutdown();
    assert_eq!(std::fs::read_to_string(&remote_config).unwrap(), config);
}
