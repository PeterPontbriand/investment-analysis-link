//! Messages on a connection: a four-byte length, then JSON.

use std::io;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::roster::Roster;

/// The largest message. A full group is well below it.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// A message between two computers.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Pairing, joiner: its commitment.
    PairCommit {
        /// Commitment to the joiner's value and name.
        commitment: String,
    },
    /// Pairing, host: its commitment.
    PairChallenge {
        /// Commitment to the host's value and name.
        commitment: String,
    },
    /// Pairing: one side's committed values. The joiner sends first.
    PairReveal {
        /// The side's random value in hexadecimal.
        nonce: String,
        /// The side's name.
        name: String,
        /// The port the side listens on.
        port: u16,
    },
    /// Pairing: the answer of one side's user.
    PairDecision {
        /// Whether the numbers are the same.
        accept: bool,
    },
    /// Pairing, host: both users accepted. Holds the group.
    PairWelcome {
        /// The group, with the joiner in it.
        roster: Roster,
    },
    /// A member sends its group, and the port it listens on.
    Sync {
        /// The port the sender listens on.
        port: u16,
        /// The sender's group.
        roster: Roster,
    },
    /// The answer to `Sync`: the merged group.
    SyncReply {
        /// The receiver's group after the merge.
        roster: Roster,
    },
    /// A member asks whether a service is shared.
    Find {
        /// The service's name.
        service: String,
    },
    /// A member asks to connect to a shared service. After the answer, the connection carries the app's bytes.
    Connect {
        /// The service's name.
        service: String,
    },
    /// The answer to `Find` and `Connect`.
    Service {
        /// The port of the service there, or `None` when it cannot be used.
        port: Option<u16>,
    },
    /// The request is refused.
    Refused {
        /// Whether the sender of the request was removed from the group.
        removed: bool,
    },
}

/// Write one message.
pub async fn write<W: AsyncWrite + Unpin, M: Serialize>(
    writer: &mut W,
    message: &M,
) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    if body.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::other("the message is too large"));
    }
    let length = u32::try_from(body.len()).map_err(io::Error::other)?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend_from_slice(&body);
    writer.write_all(&frame).await?;
    writer.flush().await
}

/// Read one message. Not safe to cancel: keep the future until it ends.
pub async fn read<R: AsyncRead + Unpin, M: DeserializeOwned>(reader: &mut R) -> io::Result<M> {
    let mut length = [0; 4];
    reader.read_exact(&mut length).await?;
    let length = usize::try_from(u32::from_be_bytes(length)).map_err(io::Error::other)?;
    if length > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the message is too large",
        ));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
