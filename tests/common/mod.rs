//! Nodes on the loopback address, for the tests.

use std::net::{Ipv4Addr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::mpsc;

use investment_analysis_link::net::Reach;
use investment_analysis_link::node::{Config, Failure, Node, PairingEvent};

pub struct Peer {
    pub node: Arc<Node>,
    pub folder: TempDir,
    pub port: u16,
}

/// A port of its own for each test computer. A computer that is not paired does not hold its port, so the ports
/// lie below the range that systems give to outgoing connections and to "any free port".
pub fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    // Test programs run one after another, but each starts at its own place to be sure.
    let base = 20_000 + u16::try_from(std::process::id() % 100).unwrap() * 100;
    loop {
        let port = base + NEXT.fetch_add(4, Ordering::Relaxed);
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

pub fn open(folder: &TempDir, port: u16, name: &str) -> Arc<Node> {
    open_with_idle(folder, port, name, Duration::from_secs(60))
}

pub fn open_with_idle(folder: &TempDir, port: u16, name: &str, idle: Duration) -> Arc<Node> {
    Node::open(Config {
        folder: folder.path().to_path_buf(),
        reach: Reach::Loopback,
        port,
        name: name.to_string(),
        // Each test computer has its own local ports, so no other test takes a port that one of them gave up.
        first_local_port: port - 10_000,
        idle,
    })
    .unwrap()
}

pub fn peer(name: &str) -> Peer {
    let folder = tempfile::tempdir().unwrap();
    let port = free_port();
    let node = open(&folder, port, name);
    Peer { node, folder, port }
}

pub type Answer = tokio::sync::oneshot::Sender<bool>;

pub async fn number(events: &mut mpsc::Receiver<PairingEvent>) -> (String, String, Answer) {
    match events.recv().await {
        Some(PairingEvent::Number {
            number,
            name,
            answer,
        }) => (number, name, answer),
        other => panic!("expected a number, got {other:?}"),
    }
}

pub async fn end(events: &mut mpsc::Receiver<PairingEvent>) -> Result<String, Failure> {
    match events.recv().await {
        Some(PairingEvent::Joined { name }) => Ok(name),
        Some(PairingEvent::Failed(failure)) => Err(failure),
        other => panic!("expected the end, got {other:?}"),
    }
}

/// Run one pairing with the two answers. Returns how each side ended.
pub async fn pair(
    host: &Peer,
    joiner: &Peer,
    host_accepts: bool,
    joiner_accepts: bool,
) -> (Result<String, Failure>, Result<String, Failure>) {
    let (address, mut hosting) = host.node.add(None).await.unwrap();
    let mut joining = joiner.node.join(address, None).await.unwrap();
    let (host_number, host_sees, host_answer) = number(&mut hosting).await;
    let (joiner_number, joiner_sees, joiner_answer) = number(&mut joining).await;
    assert_eq!(host_number, joiner_number);
    assert_eq!(host_number.len(), 6);
    assert_ne!(host_sees, joiner_sees);
    host_answer.send(host_accepts).unwrap();
    joiner_answer.send(joiner_accepts).unwrap();
    tokio::join!(end(&mut hosting), end(&mut joining))
}

pub async fn pair_yes(host: &Peer, joiner: &Peer) {
    let (hosted, joined) = pair(host, joiner, true, true).await;
    hosted.unwrap();
    joined.unwrap();
}
