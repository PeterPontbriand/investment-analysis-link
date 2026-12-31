//! What this computer shares, and what it has opened on other computers. Kept in one private file.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::store::write_private;

const SERVICES_FILE: &str = "services.json";

/// The most services one computer shares, and the most it opens.
pub const MAX_SERVICES: usize = 32;

/// A service of another computer that has a local address here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// The other computer's ID.
    pub computer: String,
    /// The service's name.
    pub service: String,
    /// The port of the local address on this computer.
    pub local_port: u16,
    /// The port that the service has on the other computer.
    pub remote_port: u16,
}

/// The shared and opened services.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Services {
    /// The services that this computer shares: name and local port.
    pub shared: BTreeMap<String, u16>,
    /// The services of other computers that are open here.
    pub opened: Vec<Opened>,
}

impl Services {
    /// Read the stored services, or none.
    pub fn load(folder: &Path) -> io::Result<Self> {
        match std::fs::read(folder.join(SERVICES_FILE)) {
            Ok(content) => serde_json::from_slice(&content).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Store the services.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let content = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_private(&folder.join(SERVICES_FILE), &content)
    }

    /// The open service of this computer and name.
    pub fn find(&self, computer: &str, service: &str) -> Option<&Opened> {
        self.opened
            .iter()
            .find(|opened| opened.computer == computer && opened.service == service)
    }
}

/// Whether a text can name a service: 1 to 32 lower-case letters, digits and hyphens.
pub fn is_service_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}
