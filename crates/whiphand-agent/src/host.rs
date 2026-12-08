//! The engine thread and the clients connected to it.
//!
//! Core's engine futures are `!Send` (the `Frontend` trait hands out
//! `LocalFuture`s), so everything runs on one thread with a current-thread
//! runtime and a `LocalSet`, as the CLI does. The host's handle is `Send`:
//! callers on any thread connect clients and send lines over a channel.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use whiphand_core::adapters::harness_catalog::HarnessCatalog;
use whiphand_core::adapters::models::ModelCatalog;
use whiphand_core::jsval;

use crate::app_state::AppStateStore;

/// The engine thread's stack: the engine recurses through nested steps.
const STACK: usize = 64 << 20;

/// How long a shutdown waits for in-flight work to finish.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Where a client receives its lines. Called on the engine thread.
pub type Sink = Box<dyn Fn(String) + Send + 'static>;

/// What a client may call: the desktop everything, a browser on the LAN the
/// remote partition only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientKind {
    Desktop,
    Remote,
}

/// Where the agent keeps its own files.
#[derive(Clone, Debug)]
pub struct HostConfig {
    pub app_state_path: PathBuf,
    pub remote_config_path: PathBuf,
    /// Where the host keeps the built web UI (the Tauri resources), if anywhere.
    pub web_root: Option<PathBuf>,
    pub timings: crate::frontend::SessionTimings,
    /// Whether this host runs remote access at all. A second front end in
    /// another process (the TUI) turns it off, so it never binds the port the
    /// desktop's `remote-access.json` names. Ignored without the `remote`
    /// feature, which leaves it out entirely.
    pub remote: bool,
}

impl HostConfig {
    /// The locations the TS agent used, from this process's environment.
    pub fn from_env() -> Self {
        Self {
            app_state_path: crate::app_state::resolve_app_state_path(),
            remote_config_path: crate::app_state::resolve_remote_config_path(),
            web_root: None,
            timings: crate::frontend::SessionTimings::default(),
            remote: true,
        }
    }
}

pub(crate) enum Msg {
    Connect {
        id: u64,
        kind: ClientKind,
        sink: Sink,
    },
    Line {
        id: u64,
        line: String,
    },
    Disconnect {
        id: u64,
    },
    Shutdown(oneshot::Sender<()>),
    /// The remote server's listening state or client count changed.
    #[cfg_attr(not(feature = "remote"), allow(dead_code))]
    RemoteStatusChanged,
}

/// The agent, running on its own thread.
pub struct Host {
    tx: mpsc::UnboundedSender<Msg>,
    /// Shared with the remote server, which numbers its own clients.
    next_id: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

/// One connection. Dropping it disconnects.
pub struct Client {
    id: u64,
    tx: mpsc::UnboundedSender<Msg>,
}

impl Client {
    /// Hands one request line to the agent; the response arrives on the sink.
    pub fn send(&self, line: String) {
        let _ = self.tx.send(Msg::Line { id: self.id, line });
    }

    /// The id the agent knows this client by (`remote-N` style labels are
    /// the remote server's concern).
    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Disconnect { id: self.id });
    }
}

impl Host {
    pub fn start(config: HostConfig) -> std::io::Result<Host> {
        let (tx, rx) = mpsc::unbounded_channel();
        let next_id = Arc::new(AtomicU64::new(1));
        let (inbox, ids) = (tx.clone(), next_id.clone());
        let thread = std::thread::Builder::new()
            .name("whiphand-agent".into())
            .stack_size(STACK)
            .spawn(move || run(config, rx, inbox, ids))?;
        Ok(Host {
            tx,
            next_id,
            thread: Some(thread),
        })
    }

    pub fn connect(&self, kind: ClientKind, sink: Sink) -> Client {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Connect { id, kind, sink });
        Client {
            id,
            tx: self.tx.clone(),
        }
    }

    /// False once the engine thread has exited, by shutdown or by a panic
    /// outside any one request. Every client's sink has been dropped by then.
    pub fn is_running(&self) -> bool {
        !self.tx.is_closed()
    }

    /// Stops the agent: in-flight runs are cancelled and given a moment to
    /// write their final state, then the thread exits.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let (done, wait) = oneshot::channel();
        if self.tx.send(Msg::Shutdown(done)).is_ok() {
            let _ = wait.blocking_recv();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.stop();
        }
    }
}

struct ClientEntry {
    kind: ClientKind,
    sink: Sink,
}

/// Everything the handlers share. Lives on the engine thread only.
pub struct Agent {
    clients: RefCell<BTreeMap<u64, ClientEntry>>,
    pub app_state: AppStateStore,
    pub models: ModelCatalog,
    pub harness: HarnessCatalog,
    pub jobs: crate::jobs::Jobs,
    pub scrollback: RefCell<crate::scrollback::Scrollback>,
    pub pty_sizes: RefCell<crate::pty_sizes::PtySizes>,
    pub timings: crate::frontend::SessionTimings,
    /// None when the host was started with remote access off.
    #[cfg(feature = "remote")]
    pub remote: Option<crate::remote::RemoteController>,
}

/// The request's origin, as a handler sees it.
#[derive(Clone, Copy, Debug)]
pub struct RequestCtx {
    pub client_id: u64,
    pub kind: ClientKind,
}

impl Agent {
    /// Whether this agent answers `method`: the `remoteAccess*` methods
    /// exist only while remote access is built in and switched on.
    pub fn serves(&self, method: &str) -> bool {
        crate::handlers::exists(method)
            && (self.has_remote() || !method.starts_with("remoteAccess"))
    }

    #[cfg(feature = "remote")]
    fn has_remote(&self) -> bool {
        self.remote.is_some()
    }

    #[cfg(not(feature = "remote"))]
    fn has_remote(&self) -> bool {
        false
    }

    pub(crate) fn new(
        config: HostConfig,
        inbox: mpsc::UnboundedSender<Msg>,
        next_id: Arc<AtomicU64>,
    ) -> Rc<Agent> {
        // Only the remote server numbers clients or writes to the inbox.
        #[cfg(not(feature = "remote"))]
        let _ = (inbox, next_id);
        let agent = Rc::new_cyclic(|weak: &std::rc::Weak<Agent>| {
            let weak = weak.clone();
            Agent {
                clients: RefCell::new(BTreeMap::new()),
                app_state: AppStateStore::new(
                    config.app_state_path,
                    Box::new(move |state| {
                        if let Some(agent) = weak.upgrade() {
                            agent.notify("appStateChanged", state);
                        }
                    }),
                ),
                models: ModelCatalog::default(),
                harness: HarnessCatalog::default(),
                jobs: crate::jobs::Jobs::default(),
                scrollback: RefCell::new(crate::scrollback::Scrollback::default()),
                pty_sizes: RefCell::new(crate::pty_sizes::PtySizes::default()),
                timings: config.timings,
                #[cfg(feature = "remote")]
                remote: config.remote.then(|| {
                    crate::remote::RemoteController::new(
                        crate::remote::config::RemoteAccessStore::new(config.remote_config_path),
                        crate::remote::server::RemoteServer::new(inbox, next_id),
                        config.web_root,
                    )
                }),
            }
        });
        agent.app_state.sweep_orphan_drafts();
        agent
    }

    /// Sends a notification to every client, through the scrollback first,
    /// which records it and stamps `seq` where one belongs.
    pub fn notify(&self, method: &str, mut params: Value) {
        self.scrollback.borrow_mut().record(method, &mut params);
        let line = notification_line(method, params);
        for client in self.clients.borrow().values() {
            (client.sink)(line.clone());
        }
    }

    /// A client added on the engine thread itself (the session tests).
    #[cfg(all(test, unix))]
    pub(crate) fn add_client(&self, id: u64, kind: ClientKind, sink: Sink) {
        self.clients
            .borrow_mut()
            .insert(id, ClientEntry { kind, sink });
    }

    fn send_to(&self, id: u64, line: String) {
        if let Some(client) = self.clients.borrow().get(&id) {
            (client.sink)(line);
        }
    }

    fn kind_of(&self, id: u64) -> Option<ClientKind> {
        self.clients.borrow().get(&id).map(|c| c.kind)
    }
}

/// The protocol line of one notification. `method` comes first, which
/// [`crate::batch::is_notification`] relies on.
pub fn notification_line(method: &str, params: Value) -> String {
    let mut msg = serde_json::Map::new();
    msg.insert("method".into(), Value::String(method.into()));
    msg.insert("params".into(), params);
    jsval::stringify_compact(&jsval::from_json(&Value::Object(msg)))
}

fn run(
    config: HostConfig,
    mut rx: mpsc::UnboundedReceiver<Msg>,
    inbox: mpsc::UnboundedSender<Msg>,
    next_id: Arc<AtomicU64>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("the agent's runtime");
    let local = tokio::task::LocalSet::new();
    local.block_on(&rt, async move {
        let agent = Agent::new(config, inbox, next_id);
        // Off unless enabled in an earlier session; a failure is reported
        // through remoteAccessGet, never fatal.
        #[cfg(feature = "remote")]
        if agent.remote.is_some() {
            let starting = agent.clone();
            tokio::task::spawn_local(async move {
                if let Some(remote) = &starting.remote {
                    remote.apply_config().await;
                }
            });
        }
        let mut requests = tokio::task::JoinSet::new();
        loop {
            let msg = tokio::select! {
                msg = rx.recv() => msg,
                // Reaps finished requests so the set does not grow.
                Some(_) = requests.join_next(), if !requests.is_empty() => continue,
            };
            let Some(msg) = msg else { break };
            match msg {
                Msg::Connect { id, kind, sink } => {
                    agent
                        .clients
                        .borrow_mut()
                        .insert(id, ClientEntry { kind, sink });
                }
                Msg::Disconnect { id } => {
                    agent.clients.borrow_mut().remove(&id);
                    // A closed window must not keep constraining a terminal.
                    agent.pty_sizes.borrow_mut().forget(id);
                }
                Msg::Line { id, line } => {
                    let Some(kind) = agent.kind_of(id) else {
                        continue;
                    };
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let agent = agent.clone();
                    let line = trimmed.to_string();
                    // Each request runs on its own, so responses can come back
                    // out of order, as they did from the TS agent.
                    requests.spawn_local(async move {
                        let ctx = RequestCtx {
                            client_id: id,
                            kind,
                        };
                        // Its own task, so a handler that panics fails only
                        // its request; the caller still gets an answer.
                        let handler = {
                            let (agent, line) = (agent.clone(), line.clone());
                            tokio::task::spawn_local(async move {
                                crate::rpc::handle_line(&agent, ctx, &line).await
                            })
                        };
                        let response = handler
                            .await
                            .unwrap_or_else(|_| crate::rpc::panicked(&line));
                        agent.send_to(id, response);
                    });
                }
                Msg::RemoteStatusChanged => {
                    #[cfg(feature = "remote")]
                    if agent.remote.as_ref().is_some_and(|r| r.should_publish()) {
                        let agent = agent.clone();
                        tokio::task::spawn_local(async move {
                            if let Some(remote) = &agent.remote {
                                let state = remote.public_state().await;
                                agent.notify("remoteAccessChanged", state);
                            }
                        });
                    }
                }
                Msg::Shutdown(done) => {
                    // Running jobs are cancelled and get a moment to write
                    // their final state, so their run.json does not stay
                    // 'running'; requests already received still get answers.
                    let live: Vec<_> = agent
                        .jobs
                        .list()
                        .into_iter()
                        .filter(|j| j.status.get() == whiphand_protocol::JobStatus::Running)
                        .collect();
                    for job in &live {
                        job.cancel.cancel();
                        crate::jobs::abandon_manual(job, "run cancelled");
                    }
                    let drain = async {
                        while requests.join_next().await.is_some() {}
                        for job in &live {
                            job.done.cancelled().await;
                        }
                    };
                    let _ = tokio::time::timeout(SHUTDOWN_GRACE, drain).await;
                    #[cfg(feature = "remote")]
                    if let Some(remote) = &agent.remote {
                        remote.stop().await;
                    }
                    let _ = done.send(());
                    break;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc as std_mpsc;

    struct Flag(Arc<AtomicBool>);

    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn config(dir: &std::path::Path) -> HostConfig {
        HostConfig {
            app_state_path: dir.join("app-state.json"),
            remote_config_path: dir.join("remote-access.json"),
            web_root: None,
            timings: crate::frontend::SessionTimings::default(),
            remote: true,
        }
    }

    // The desktop learns the agent is gone from its sink being dropped.
    #[test]
    fn answers_and_drops_every_sink_when_the_engine_thread_exits() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::start(config(dir.path())).unwrap();
        assert!(host.is_running());
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Flag(dropped.clone());
        let (tx, rx) = std_mpsc::channel();
        let client = host.connect(
            ClientKind::Desktop,
            Box::new(move |line| {
                let _ = &flag;
                let _ = tx.send(line);
            }),
        );
        client.send(r#"{"id":1,"method":"hello","params":{}}"#.into());
        let answer = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(answer.starts_with(r#"{"id":1,"result":"#), "{answer}");
        assert!(!dropped.load(Ordering::SeqCst));
        host.shutdown();
        assert!(dropped.load(Ordering::SeqCst));
    }

    // A second front end beside the desktop shares its remote-access.json,
    // and must neither bind that port nor offer the methods.
    #[test]
    fn with_remote_off_the_port_stays_free_and_remote_methods_are_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(
            dir.path().join("remote-access.json"),
            format!(
                r#"{{"schemaVersion":1,"enabled":true,"port":{port},"token":"{}"}}"#,
                "t".repeat(43)
            ),
        )
        .unwrap();
        let host = Host::start(HostConfig {
            remote: false,
            ..config(dir.path())
        })
        .unwrap();
        let (tx, rx) = std_mpsc::channel();
        let client = host.connect(
            ClientKind::Desktop,
            Box::new(move |line| {
                let _ = tx.send(line);
            }),
        );
        client.send(r#"{"id":1,"method":"remoteAccessGet","params":{}}"#.into());
        let answer = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(
            answer,
            r#"{"id":1,"error":{"code":-32601,"message":"method not found: remoteAccessGet"}}"#
        );
        // hello answered means startup (where apply_config would run) is done.
        client.send(r#"{"id":2,"method":"hello","params":{}}"#.into());
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        std::net::TcpListener::bind(("0.0.0.0", port)).expect("the port is still free");
        drop(client);
        host.shutdown();
    }
}
