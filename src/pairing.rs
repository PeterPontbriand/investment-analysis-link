//! The values of a pairing: the two commitments and the number both computers show.
//!
//! Each side commits to a random value and its name before it sees the other side's value. Neither side can pick its
//! value to steer the number. A computer in between presents its own certificate to each side, so the two numbers
//! differ, except once in a million.

use ring::rand::{SecureRandom, SystemRandom};

use crate::identity::to_hex;

const JOINER_LABEL: &[u8] = b"ian-link-commit-joiner-1";
const HOST_LABEL: &[u8] = b"ian-link-commit-host-1";
const NUMBER_LABEL: &[u8] = b"ian-link-number-1";

/// The bytes of a pairing value.
pub const NONCE_BYTES: usize = 16;

/// Which computer of a pairing: the one that shows "Add a computer" (host), or the one that joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The computer that adds another.
    Host,
    /// The computer that joins.
    Joiner,
}

/// What one side reveals: its certificate, random value and name.
pub struct Party<'a> {
    /// The certificate the side presented on the connection.
    pub certificate: &'a [u8],
    /// The side's random value.
    pub nonce: &'a [u8],
    /// The side's name.
    pub name: &'a str,
}

/// Return a new random pairing value.
pub fn new_nonce() -> std::io::Result<Vec<u8>> {
    let mut nonce = vec![0; NONCE_BYTES];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| std::io::Error::other("no random numbers are available"))?;
    Ok(nonce)
}

/// Hash the parts, each after its length, so no two lists of parts give the same input.
fn digest(parts: &[&[u8]]) -> ring::digest::Digest {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    for part in parts {
        context.update(&(part.len() as u64).to_be_bytes());
        context.update(part);
    }
    context.finish()
}

/// Return a side's commitment to its value and name.
pub fn commitment(side: Side, nonce: &[u8], name: &str) -> String {
    let label = match side {
        Side::Host => HOST_LABEL,
        Side::Joiner => JOINER_LABEL,
    };
    to_hex(digest(&[label, nonce, name.as_bytes()]).as_ref())
}

/// Return the six-digit number over both certificates, values and names.
pub fn comparison_number(host: &Party<'_>, joiner: &Party<'_>) -> String {
    let digest = digest(&[
        NUMBER_LABEL,
        host.certificate,
        joiner.certificate,
        host.nonce,
        joiner.nonce,
        host.name.as_bytes(),
        joiner.name.as_bytes(),
    ]);
    let value = digest
        .as_ref()
        .iter()
        .take(8)
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    format!("{:06}", value % 1_000_000)
}

/// Return the number as a person reads it: two groups of three digits.
pub fn display_number(number: &str) -> String {
    match number.split_at_checked(3) {
        Some((first, second)) => format!("{first} {second}"),
        None => number.to_string(),
    }
}
