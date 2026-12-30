//! How the commands of `ian-link` talk to the running service, on this computer only.
//!
//! The service listens on the loopback address and writes its port and a random token to a private file. This
//! channel is internal: applications do not use it.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::identity::to_hex;
use crate::node::{Computer, Failure, Node, PairingEvent};
use crate::pairing::new_nonce;
use crate::store::write_private;
use crate::wire;

const CONTROL_FILE: &str = "control.json";
const FIRST_MESSAGE_TIMEOUT: Duration = Duration::from_secs(10);

/// A command.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Open "Add a computer".
    Add {
        /// A name for this computer, when it is not paired yet.
        name: Option<String>,
    },
    /// Join a computer that has "Add a computer" open.
    Join {
        /// The other computer's address and port.
        address: SocketAddrV4,
        /// A name for this computer.
        name: Option<String>,
    },
    /// List the paired computers.
    List,
    /// Ask each paired computer whether it answers.
    Check,
    /// Remove a paired computer.
    Remove {
        /// Its name, or the start of its ID.
        computer: String,
    },
    /// Leave the group.
    Leave,
}

/// What the service sends back.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    /// "Add a computer" is open.
    Waiting {
        /// The address the other computer types.
        address: SocketAddrV4,
    },
    /// Both computers show this number. The client sends an [`Answer`].
    Number {
        /// The six digits.
        number: String,
        /// The other computer's name.
        name: String,
    },
    /// The computers are paired.
    Joined {
        /// The other computer's name.
        name: String,
    },
    /// The computers of the group.
    Computers {
        /// One entry for each.
        computers: Vec<Listed>,
    },
    /// A computer was removed.
    Removed {
        /// Its name.
        name: String,
    },
    /// This computer left the group.
    Left,
    /// The command failed.
    Failed {
        /// What a user reads.
        message: String,
    },
}

/// One computer in [`Reply::Computers`].
#[derive(Debug, Serialize, Deserialize)]
pub struct Listed {
    /// The computer's ID.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Whether it is this computer.
    pub this: bool,
    /// Where it was last reached.
    pub address: Option<SocketAddrV4>,
    /// Whether it answered, after `check`.
    pub reached: Option<bool>,
}

impl From<Computer> for Listed {
    fn from(computer: Computer) -> Self {
        Self {
            id: computer.id,
            name: computer.name,
            this: computer.this,
            address: computer.address,
            reached: computer.reached,
        }
    }
}

/// The user's answer to [`Reply::Number`].
#[derive(Debug, Serialize, Deserialize)]
pub struct Answer {
    /// Whether the numbers are the same.
    pub accept: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    token: String,
    command: Command,
}

#[derive(Debug, Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    token: String,
}

/// Run one command. Sends each reply to `replies` and takes the user's answer from `answers`.
///
/// The command ends early when the other end of `replies` is dropped.
pub async fn run(
    node: Arc<Node>,
    command: Command,
    replies: mpsc::Sender<Reply>,
    mut answers: mpsc::Receiver<bool>,
) {
    let result = match command {
        Command::Add { name } => match node.add(name.as_deref()).await {
            Ok((address, events)) => {
                if replies.send(Reply::Waiting { address }).await.is_ok() {
                    relay(events, &replies, &mut answers).await;
                }
                node.close_abandoned_window().await;
                return;
            }
            Err(failure) => Err(failure),
        },
        Command::Join { address, name } => match node.join(address, name.as_deref()).await {
            Ok(events) => {
                relay(events, &replies, &mut answers).await;
                return;
            }
            Err(failure) => Err(failure),
        },
        Command::List => Ok(listed(node.computers().await)),
        Command::Check => Ok(listed(node.check().await)),
        Command::Remove { computer } => node
            .remove(&computer)
            .await
            .map(|name| Reply::Removed { name }),
        Command::Leave => node.leave().await.map(|()| Reply::Left),
    };
    let reply = result.unwrap_or_else(|failure| failed(&failure));
    let _ = replies.send(reply).await;
}

fn failed(failure: &Failure) -> Reply {
    Reply::Failed {
        message: failure.to_string(),
    }
}

fn listed(computers: Vec<Computer>) -> Reply {
    Reply::Computers {
        computers: computers.into_iter().map(Listed::from).collect(),
    }
}

/// Pass the events of a pairing on until it ends or the client goes away.
async fn relay(
    mut events: mpsc::Receiver<PairingEvent>,
    replies: &mpsc::Sender<Reply>,
    answers: &mut mpsc::Receiver<bool>,
) {
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            () = replies.closed() => return,
        };
        match event {
            Some(PairingEvent::Number {
                number,
                name,
                answer,
            }) => {
                if replies.send(Reply::Number { number, name }).await.is_err() {
                    return;
                }
                let accept = tokio::select! {
                    accept = answers.recv() => accept.unwrap_or(false),
                    () = replies.closed() => false,
                    // The pairing ended before the user answered.
                    Some(PairingEvent::Failed(failure)) = events.recv() => {
                        let _ = replies.send(failed(&failure)).await;
                        return;
                    }
                };
                let _ = answer.send(accept);
            }
            Some(PairingEvent::Joined { name }) => {
                let _ = replies.send(Reply::Joined { name }).await;
                return;
            }
            Some(PairingEvent::Failed(failure)) => {
                let _ = replies.send(failed(&failure)).await;
                return;
            }
            None => return,
        }
    }
}

/// Serve the commands of this computer until the returned task is aborted.
pub async fn serve(node: Arc<Node>, folder: &Path) -> io::Result<JoinHandle<()>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let endpoint = Endpoint {
        port: listener.local_addr()?.port(),
        token: to_hex(&[new_nonce()?, new_nonce()?].concat()),
    };
    let content = serde_json::to_vec(&endpoint).map_err(io::Error::other)?;
    write_private(&folder.join(CONTROL_FILE), &content)?;
    Ok(tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            };
            let node = Arc::clone(&node);
            let token = endpoint.token.clone();
            tokio::spawn(async move {
                let _ = answer(node, stream, &token).await;
            });
        }
    }))
}

async fn answer(node: Arc<Node>, stream: TcpStream, token: &str) -> io::Result<()> {
    let (mut reader, mut writer) = stream.into_split();
    let request: Request = tokio::time::timeout(FIRST_MESSAGE_TIMEOUT, wire::read(&mut reader))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let equal = ring::digest::digest(&ring::digest::SHA256, request.token.as_bytes()).as_ref()
        == ring::digest::digest(&ring::digest::SHA256, token.as_bytes()).as_ref();
    if !equal {
        return Ok(());
    }
    let (replies, mut outgoing) = mpsc::channel(4);
    let (incoming, answers) = mpsc::channel(1);
    let command = tokio::spawn(run(node, request.command, replies, answers));
    // The read side ends when the client goes away. That closes the reply channel, which ends the command.
    let mut read = tokio::spawn(async move {
        while let Ok(Answer { accept }) = wire::read(&mut reader).await {
            if incoming.send(accept).await.is_err() {
                break;
            }
        }
    });
    loop {
        tokio::select! {
            reply = outgoing.recv() => {
                let Some(reply) = reply else { break };
                wire::write(&mut writer, &reply).await?;
            }
            _ = &mut read => break,
        }
    }
    drop(outgoing);
    read.abort();
    let _ = command.await;
    Ok(())
}

/// A connection to the running service.
pub struct Client {
    stream: TcpStream,
}

impl Client {
    /// Send a command to the service that owns `folder`.
    pub async fn send(folder: &Path, command: Command) -> io::Result<Self> {
        let content = std::fs::read(folder.join(CONTROL_FILE))?;
        let endpoint: Endpoint = serde_json::from_slice(&content).map_err(io::Error::other)?;
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.port)).await?;
        let request = Request {
            token: endpoint.token,
            command,
        };
        wire::write(&mut stream, &request).await?;
        Ok(Self { stream })
    }

    /// The next reply.
    pub async fn reply(&mut self) -> io::Result<Reply> {
        wire::read(&mut self.stream).await
    }

    /// Answer a [`Reply::Number`].
    pub async fn answer(&mut self, accept: bool) -> io::Result<()> {
        wire::write(&mut self.stream, &Answer { accept }).await
    }
}
