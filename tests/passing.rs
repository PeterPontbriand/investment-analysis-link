//! Sharing a service and passing the connections of an app between two computers.

// A test fails by panicking.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use common::{Peer, open_with_idle, pair_yes, peer};
use investment_analysis_link::control::{self, Client, Command, Reply};
use investment_analysis_link::identity::Identity;
use investment_analysis_link::node::Failure;
use investment_analysis_link::tls::Tls;
use investment_analysis_link::wire::{self, Message};

/// An app that sends back what it gets, and closes when the other side does.
async fn echo_app() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut reader, mut writer) = stream.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
                let _ = writer.shutdown().await;
            });
        }
    });
    port
}

async fn echoes(stream: &mut TcpStream, text: &[u8]) {
    stream.write_all(text).await.unwrap();
    let mut answer = vec![0; text.len()];
    timeout(Duration::from_secs(10), stream.read_exact(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer, text);
}

/// Whether the connection ends soon.
async fn closes(stream: &mut TcpStream) -> bool {
    let mut byte = [0];
    matches!(
        timeout(Duration::from_secs(5), stream.read(&mut byte)).await,
        Ok(Ok(0) | Err(_))
    )
}

/// Two paired computers, the second sharing an app as "echo".
async fn pair_with_app() -> (Peer, Peer, u16) {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    pair_yes(&a, &b).await;
    let port = echo_app().await;
    b.node.share("echo", port).await.unwrap();
    (a, b, port)
}

#[tokio::test(flavor = "multi_thread")]
async fn bytes_pass_both_ways_to_the_shared_app() {
    let (a, _b, port) = pair_with_app().await;
    let route = a.node.open_service("echo", "Laptop").await.unwrap();
    assert!(route.reached);
    assert_eq!(route.host, SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    assert!(route.address.ip().is_loopback());
    assert_eq!(route.address.port(), a.port - 10_000);

    // More than any buffer holds, sent and received at once, and then one side ends.
    let data: Vec<u8> = (0..3_000_000_u32)
        .map(|value| (value % 251) as u8)
        .collect();
    let stream = TcpStream::connect(route.address).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let sent = data.clone();
    let sending = tokio::spawn(async move {
        writer.write_all(&sent).await.unwrap();
        writer.shutdown().await.unwrap();
    });
    let mut received = Vec::new();
    timeout(Duration::from_secs(20), reader.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    sending.await.unwrap();
    assert!(received == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_local_address_stays_after_a_restart() {
    let (a, _b, _) = pair_with_app().await;
    let first = a.node.open_service("echo", "Laptop").await.unwrap();
    let again = a.node.open_service("echo", "Laptop").await.unwrap();
    assert_eq!(first.address, again.address);
    a.node.stop().await;
    assert!(TcpStream::connect(first.address).await.is_err());

    let node = common::open(&a.folder, a.port, "ignored");
    node.listen_as_needed().await.unwrap();
    node.start_forwards().await;
    let mut stream = TcpStream::connect(first.address).await.unwrap();
    echoes(&mut stream, b"after the restart").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_shared_service_can_be_opened() {
    let (a, b, _) = pair_with_app().await;
    assert!(matches!(
        a.node.open_service("other", "Laptop").await,
        Err(Failure::NotShared)
    ));
    assert!(matches!(
        a.node.open_service("echo", "Nobody").await,
        Err(Failure::UnknownComputer)
    ));
    assert!(matches!(
        b.node.share("Bad Name", 1).await,
        Err(Failure::BadName)
    ));
    b.node.stop().await;
    assert!(matches!(
        a.node.open_service("echo", "Laptop").await,
        Err(Failure::Unreachable)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_service_stays_when_its_computer_is_off() {
    let (a, b, _) = pair_with_app().await;
    let first = a.node.open_service("echo", "Laptop").await.unwrap();
    b.node.stop().await;
    let off = a.node.open_service("echo", "Laptop").await.unwrap();
    assert!(!off.reached);
    assert_eq!((off.address, off.host), (first.address, first.host));
    let mut stream = TcpStream::connect(off.address).await.unwrap();
    assert!(closes(&mut stream).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_app_gives_a_closed_connection() {
    let (a, b, _) = pair_with_app().await;
    let free = common::free_port();
    b.node.share("gone", free).await.unwrap();
    let route = a.node.open_service("gone", "Laptop").await.unwrap();
    let mut stream = TcpStream::connect(route.address).await.unwrap();
    assert!(closes(&mut stream).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn withdrawing_a_service_closes_its_connections() {
    let (a, b, _) = pair_with_app().await;
    let route = a.node.open_service("echo", "Laptop").await.unwrap();
    let mut stream = TcpStream::connect(route.address).await.unwrap();
    echoes(&mut stream, b"one").await;
    b.node.unshare("echo").await.unwrap();
    assert!(closes(&mut stream).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_takes_the_local_address_away() {
    let (a, _b, _) = pair_with_app().await;
    let route = a.node.open_service("echo", "Laptop").await.unwrap();
    let mut stream = TcpStream::connect(route.address).await.unwrap();
    echoes(&mut stream, b"one").await;
    a.node.close("echo", "Laptop").await.unwrap();
    assert!(closes(&mut stream).await);
    assert!(TcpStream::connect(route.address).await.is_err());
    assert!(matches!(
        a.node.close("echo", "Laptop").await,
        Err(Failure::NotOpen)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn removal_closes_connections_on_both_computers() {
    // The computer that shares removes, then the computer that opened removes.
    for sharer_removes in [true, false] {
        let (a, b, _) = pair_with_app().await;
        let route = a.node.open_service("echo", "Laptop").await.unwrap();
        let mut stream = TcpStream::connect(route.address).await.unwrap();
        echoes(&mut stream, b"one").await;
        if sharer_removes {
            b.node.remove("Desk").await.unwrap();
        } else {
            a.node.remove("Laptop").await.unwrap();
        }
        assert!(closes(&mut stream).await);
        assert!(a.node.services().await.opened.is_empty());
        assert!(TcpStream::connect(route.address).await.is_err());
        // The computer that was removed forgets what it shared.
        if !sharer_removes {
            assert!(b.node.services().await.shared.is_empty());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_that_does_not_know_the_computer_yet_learns_it_and_answers() {
    let (a, b, c) = (peer("Desk"), peer("Laptop"), peer("Box"));
    pair_yes(&a, &b).await;
    b.node.stop().await;
    pair_yes(&a, &c).await;
    b.node.listen_as_needed().await.unwrap();
    b.node.share("echo", echo_app().await).await.unwrap();
    let route = c.node.open_service("echo", "Laptop").await.unwrap();
    let mut stream = TcpStream::connect(route.address).await.unwrap();
    echoes(&mut stream, b"hello").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_without_bytes_closes() {
    let (a, b, _) = pair_with_app().await;
    b.node.stop().await;
    let quick = open_with_idle(&b.folder, b.port, "ignored", Duration::from_millis(300));
    quick.listen_as_needed().await.unwrap();
    let route = a.node.open_service("echo", "Laptop").await.unwrap();
    let mut stream = TcpStream::connect(route.address).await.unwrap();
    echoes(&mut stream, b"one").await;
    assert!(closes(&mut stream).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_outside_the_group_cannot_connect() {
    let (_a, b, _) = pair_with_app().await;
    let folder = tempfile::tempdir().unwrap();
    let tls = Tls::new(&Identity::load_or_create(folder.path()).unwrap()).unwrap();
    for request in [
        Message::Connect {
            service: "echo".into(),
        },
        Message::Find {
            service: "echo".into(),
        },
    ] {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, b.port))
            .await
            .unwrap();
        let (mut stream, _) = tls.connect(stream).await.unwrap();
        wire::write(&mut stream, &request).await.unwrap();
        let reply: Message = wire::read(&mut stream).await.unwrap();
        assert!(
            matches!(reply, Message::Refused { removed: false }),
            "{reply:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commands_share_and_open() {
    let (a, b) = (peer("Desk"), peer("Laptop"));
    pair_yes(&a, &b).await;
    let port = echo_app().await;
    let first = control::serve(a.node.clone(), a.folder.path())
        .await
        .unwrap();
    let second = control::serve(b.node.clone(), b.folder.path())
        .await
        .unwrap();
    let run = |folder: std::path::PathBuf, command| async move {
        let mut client = Client::send(&folder, command).await.unwrap();
        client.reply().await.unwrap()
    };
    let desk = a.folder.path().to_path_buf();
    let laptop = b.folder.path().to_path_buf();
    let service = String::from("echo");
    let shared = run(
        laptop,
        Command::Share {
            service: service.clone(),
            port,
        },
    )
    .await;
    assert!(matches!(shared, Reply::Sharing { .. }), "{shared:?}");
    let computer = String::from("Laptop");
    let opened = run(
        desk.clone(),
        Command::Open {
            service: service.clone(),
            computer: computer.clone(),
        },
    )
    .await;
    let Reply::Opened { address, .. } = opened else {
        panic!("expected the address, got {opened:?}");
    };
    echoes(&mut TcpStream::connect(address).await.unwrap(), b"hello").await;
    let listed = run(desk.clone(), Command::List).await;
    assert!(
        matches!(&listed, Reply::Computers { opened, .. } if opened.len() == 1),
        "{listed:?}"
    );
    let failed = run(
        desk,
        Command::Close {
            service: "none".into(),
            computer,
        },
    )
    .await;
    assert!(
        matches!(&failed, Reply::Failed { reason, .. } if reason == "not_open"),
        "{failed:?}"
    );
    first.abort();
    second.abort();
}
