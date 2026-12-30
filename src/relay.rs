//! Copy the bytes of two connections into each other. Nothing is read, stored or logged.

use std::io;
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, sleep_until};

const BUFFER_BYTES: usize = 16 * 1024;

fn touch(last: &Mutex<Instant>) {
    if let Ok(mut last) = last.lock() {
        *last = Instant::now();
    }
}

async fn pump<R, W>(mut reader: R, mut writer: W, last: &Mutex<Instant>) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0; BUFFER_BYTES];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            // One side finished sending. The other direction goes on.
            return writer.shutdown().await;
        }
        writer.write_all(&buffer[..count]).await?;
        writer.flush().await?;
        touch(last);
    }
}

/// Copy both ways until both sides finish, one fails, or no byte passes for `idle`.
pub async fn relay<A, B>(first: A, second: B, idle: Duration)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let last = Mutex::new(Instant::now());
    let (first_reader, first_writer) = tokio::io::split(first);
    let (second_reader, second_writer) = tokio::io::split(second);
    let copy = async {
        tokio::try_join!(
            pump(first_reader, second_writer, &last),
            pump(second_reader, first_writer, &last),
        )
    };
    let watch = async {
        loop {
            let deadline = last
                .lock()
                .map_or_else(|_| Instant::now(), |last| *last + idle);
            if deadline <= Instant::now() {
                return;
            }
            sleep_until(deadline).await;
        }
    };
    tokio::select! {
        _ = copy => {}
        () = watch => {}
    }
}
