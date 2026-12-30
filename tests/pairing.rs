//! Pairing, the group and the encrypted connection between real nodes on the loopback address.

// A test fails by panicking.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use tempfile::TempDir;
use tokio::sync::mpsc;

use investment_analysis_link::control::{self, Client, Command, Reply};
use investment_analysis_link::net::Reach;
use investment_analysis_link::node::{Computer, Config, Failure, Node, PairingEvent};

struct Peer {
    node: Arc<Node>,
    folder: TempDir,
    port: u16,
}

/// A port of its own for each test computer. A computer that is not paired does not hold its port, so the ports
/// lie below the range that systems give to outgoing connections and to "any free port".
fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(21_000);
    loop {
        let port = NEXT.fetch_add(1, Ordering::Relaxed);
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

fn open(folder: &TempDir, port: u16, name: &str) -> Arc<Node> {
    Node::open(Config {
        folder: folder.path().to_path_buf(),
        reach: Reach::Loopback,
        port,
        name: name.to_string(),
    })
    .unwrap()
}

fn peer(name: &str) -> Peer {
    let folder = tempfile::tempdir().unwrap();
    let port = free_port();
    let node = open(&folder, port, name);
    Peer { node, folder, port }
}

type Answer = tokio::sync::oneshot::Sender<bool>;

async fn number(events: &mut mpsc::Receiver<PairingEvent>) -> (String, String, Answer) {
    match events.recv().await {
        Some(PairingEvent::Number {
            number,
            name,
            answer,
        }) => (number, name, answer),
        other => panic!("expected a number, got {other:?}"),
    }
}

async fn end(events: &mut mpsc::Receiver<PairingEvent>) -> Result<String, Failure> {
    match events.recv().await {
        Some(PairingEvent::Joined { name }) => Ok(name),
        Some(PairingEvent::Failed(failure)) => Err(failure),
        other => panic!("expected the end, got {other:?}"),
    }
}

/// Run one pairing with the two answers. Returns how each side ended.
async fn pair(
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

async fn pair_yes(host: &Peer, joiner: &Peer) {
    let (hosted, joined) = pair(host, joiner, true, true).await;
    hosted.unwrap();
    joined.unwrap();
}

async fn names(peer: &Peer) -> Vec<String> {
    peer.node
        .computers()
        .await
        .into_iter()
        .map(|computer| computer.name)
        .collect()
}

fn reached(computers: &[Computer], name: &str) -> Option<bool> {
    computers
        .iter()
        .find(|computer| computer.name == name)
        .unwrap()
        .reached
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_pair_and_reach_each_other() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    assert_eq!(
        a.node.port().await,
        None,
        "an unpaired computer does not listen"
    );
    pair_yes(&a, &b).await;
    assert_eq!(names(&a).await, ["Desk", "Laptop"]);
    assert_eq!(names(&b).await, ["Laptop", "Desk"]);
    assert_eq!(reached(&a.node.check().await, "Laptop"), Some(true));
    assert_eq!(reached(&b.node.check().await, "Desk"), Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_on_either_side_pairs_nothing_and_closes_the_window() {
    for (host_accepts, joiner_accepts) in [(false, true), (true, false), (false, false)] {
        let (a, b) = (peer("Desk"), peer("Laptop"));
        let (hosted, joined) = pair(&a, &b, host_accepts, joiner_accepts).await;
        assert!(hosted.is_err() && joined.is_err());
        assert_eq!(names(&a).await, ["Desk"]);
        assert_eq!(names(&b).await, ["Laptop"]);
        assert_eq!(a.node.port().await, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_needs_an_open_window_and_one_window_takes_one_computer() {
    let (a, b, c) = (peer("Desk"), peer("Laptop"), peer("Other"));
    let (address, mut hosting) = a.node.add(None).await.unwrap();
    let mut joining = b.node.join(address, None).await.unwrap();
    let (_, _, host_answer) = number(&mut hosting).await;
    let (_, _, joiner_answer) = number(&mut joining).await;
    // A second computer gets no number while the first one is being confirmed.
    let mut second = c.node.join(address, None).await.unwrap();
    assert!(end(&mut second).await.is_err());
    host_answer.send(true).unwrap();
    joiner_answer.send(true).unwrap();
    end(&mut hosting).await.unwrap();
    end(&mut joining).await.unwrap();
    // The window is closed now, although the computer still listens.
    let mut late = c.node.join(address, None).await.unwrap();
    assert!(matches!(end(&mut late).await, Err(Failure::NotAdding)));
    assert_eq!(c.node.port().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_joins_one_member_is_paired_with_all() {
    let (a, b, c) = (peer("Desk"), peer("Laptop"), peer("Box"));
    pair_yes(&a, &b).await;
    pair_yes(&a, &c).await;
    a.node.stop().await;
    assert_eq!(reached(&c.node.check().await, "Laptop"), Some(true));
    assert_eq!(reached(&b.node.check().await, "Box"), Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_that_was_off_accepts_a_computer_that_a_member_admitted() {
    let (a, b, c) = (peer("Desk"), peer("Laptop"), peer("Box"));
    pair_yes(&a, &b).await;
    b.node.stop().await;
    pair_yes(&a, &c).await;
    a.node.stop().await;
    b.node.listen_as_needed().await.unwrap();
    assert_eq!(names(&b).await, ["Laptop", "Desk"]);
    assert_eq!(reached(&c.node.check().await, "Laptop"), Some(true));
    assert_eq!(names(&b).await, ["Laptop", "Box", "Desk"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_computer_loses_access_and_can_be_added_again() {
    let (a, b, c) = (peer("Desk"), peer("Laptop"), peer("Box"));
    pair_yes(&a, &b).await;
    pair_yes(&a, &c).await;
    assert_eq!(a.node.remove("Laptop").await.unwrap(), "Laptop");
    assert_eq!(names(&a).await, ["Desk", "Box"]);
    assert_eq!(names(&b).await, ["Laptop"]);
    assert_eq!(names(&c).await, ["Box", "Desk"]);
    assert_eq!(b.node.port().await, None);
    pair_yes(&c, &b).await;
    a.node.check().await;
    assert_eq!(names(&a).await, ["Desk", "Box", "Laptop"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_was_off_when_removed_learns_it_later() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    pair_yes(&a, &b).await;
    b.node.stop().await;
    a.node.remove("Laptop").await.unwrap();
    // The last member is gone, so the first computer stops listening. It pairs again to have a member to answer.
    let c = peer("Box");
    pair_yes(&a, &c).await;
    b.node.listen_as_needed().await.unwrap();
    assert_eq!(reached(&b.node.check().await, "Laptop"), None);
    assert_eq!(names(&b).await, ["Laptop"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_tells_the_others() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    pair_yes(&a, &b).await;
    b.node.leave().await.unwrap();
    assert_eq!(names(&a).await, ["Desk"]);
    assert_eq!(names(&b).await, ["Laptop"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_outside_the_group_is_not_answered() {
    let (a, b, stranger) = (peer("Desk"), peer("Laptop"), peer("Stranger"));
    pair_yes(&a, &b).await;
    let other = peer("Theirs");
    pair_yes(&stranger, &other).await;
    // The stranger learns where the first computer listens and sends its own group there.
    let id = a.node.id();
    let file = stranger.folder.path().join("group.json");
    let mut group: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let theirs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(a.folder.path().join("group.json")).unwrap())
            .unwrap();
    let mut entry = theirs["members"][&id].clone();
    entry["address"] = serde_json::json!(SocketAddrV4::new(Ipv4Addr::LOCALHOST, a.port));
    group["members"][&id] = entry;
    std::fs::write(&file, serde_json::to_vec(&group).unwrap()).unwrap();
    stranger.node.stop().await;
    let stranger_again = open(&stranger.folder, stranger.port, "Stranger");
    assert!(stranger_again.sync_with(&id).await.is_err());
    assert_eq!(names(&a).await, ["Desk", "Laptop"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_group_is_kept_across_a_restart() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    pair_yes(&a, &b).await;
    b.node.stop().await;
    let again = open(&b.folder, b.port, "ignored");
    assert_eq!(again.id(), b.node.id());
    again.listen_as_needed().await.unwrap();
    assert_eq!(reached(&a.node.check().await, "Laptop"), Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commands_reach_a_running_service() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    let hosting = control::serve(a.node.clone(), a.folder.path())
        .await
        .unwrap();
    let joining = control::serve(b.node.clone(), b.folder.path())
        .await
        .unwrap();

    let mut add = Client::send(a.folder.path(), Command::Add { name: None })
        .await
        .unwrap();
    let Reply::Waiting { address } = add.reply().await.unwrap() else {
        panic!("expected the address");
    };
    let mut join = Client::send(
        b.folder.path(),
        Command::Join {
            address,
            name: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(add.reply().await.unwrap(), Reply::Number { .. }));
    assert!(matches!(join.reply().await.unwrap(), Reply::Number { .. }));
    add.answer(true).await.unwrap();
    join.answer(true).await.unwrap();
    assert!(matches!(add.reply().await.unwrap(), Reply::Joined { .. }));
    assert!(matches!(join.reply().await.unwrap(), Reply::Joined { .. }));

    let mut list = Client::send(a.folder.path(), Command::List).await.unwrap();
    let Reply::Computers { computers } = list.reply().await.unwrap() else {
        panic!("expected the computers");
    };
    assert_eq!(computers.len(), 2);
    hosting.abort();
    joining.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_add_a_computer_runs_at_a_time() {
    let a = peer("Desk");
    let (_, first) = a.node.add(None).await.unwrap();
    assert!(matches!(a.node.add(None).await, Err(Failure::Busy)));
    drop(first);
    let (_, _second) = a.node.add(None).await.unwrap();
    // The end of the first command does not close the second window.
    a.node.close_abandoned_window().await;
    assert!(a.node.port().await.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_goes_away_closes_add_a_computer() {
    let a = peer("Desk");
    let service = control::serve(a.node.clone(), a.folder.path())
        .await
        .unwrap();
    let mut add = Client::send(a.folder.path(), Command::Add { name: None })
        .await
        .unwrap();
    assert!(matches!(add.reply().await.unwrap(), Reply::Waiting { .. }));
    drop(add);
    for _ in 0..100 {
        if a.node.port().await.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(a.node.port().await, None);
    service.abort();
}
