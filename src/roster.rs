//! The group: which computers are paired, as each computer keeps it.
//!
//! Every computer keeps the whole list. Two computers merge their lists when they connect. Each entry has a revision
//! that grows with every change. The higher revision wins. At equal revisions a removal wins.

use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddrV4;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::identity::{Identity, fingerprint, from_hex, to_hex, verify};
use crate::store::write_private;

const ROSTER_FILE: &str = "group.json";
const ADMISSION_LABEL: &[u8] = b"ian-link-admission-1";

/// The largest number of entries a group holds, removed computers included.
pub const MAX_ENTRIES: usize = 64;

/// The largest number of characters in a computer's name.
pub const MAX_NAME_LENGTH: usize = 64;

/// One computer of the group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// The name the user reads.
    pub name: String,
    /// The computer's certificate in hexadecimal.
    pub certificate: String,
    /// The number of the latest change to this entry.
    pub revision: u64,
    /// Whether the computer was removed.
    pub removed: bool,
    /// The ID of the member that admitted this computer.
    pub admitted_by: String,
    /// That member's signature over the computer's ID and revision.
    pub admission: String,
    /// The last private address and port the computer was reached on.
    pub address: Option<SocketAddrV4>,
}

/// The group, by computer ID.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    /// Every computer the group knows, this one and removed ones included.
    pub members: BTreeMap<String, Member>,
}

/// Return a name that is safe to show, or `None` when nothing is left of it.
pub fn checked_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    let allowed = !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_NAME_LENGTH
        && !trimmed.chars().any(is_unsafe_character);
    allowed.then(|| trimmed.to_string())
}

/// Control characters and the characters that reorder text on a screen.
fn is_unsafe_character(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn admission_statement(id: &str, revision: u64) -> Vec<u8> {
    let mut statement = ADMISSION_LABEL.to_vec();
    statement.push(0);
    statement.extend_from_slice(id.as_bytes());
    statement.extend_from_slice(&revision.to_be_bytes());
    statement
}

impl Member {
    /// The computer's ID, or `None` when the entry's certificate is not hexadecimal.
    pub fn id(&self) -> Option<String> {
        from_hex(&self.certificate).map(|certificate| fingerprint(&certificate))
    }
}

impl Roster {
    /// Return the group that holds this computer only.
    pub fn alone(identity: &Identity, name: &str) -> io::Result<Self> {
        let mut roster = Self::default();
        roster.admit(identity, identity.certificate(), name, None)?;
        Ok(roster)
    }

    /// Read the stored group, or start one with this computer only.
    pub fn load(folder: &Path, identity: &Identity, name: &str) -> io::Result<Self> {
        match std::fs::read(folder.join(ROSTER_FILE)) {
            Ok(content) => serde_json::from_slice(&content).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::alone(identity, name),
            Err(error) => Err(error),
        }
    }

    /// Store the group.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let content = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_private(&folder.join(ROSTER_FILE), &content)
    }

    /// Add a computer, or add it again after a removal. `introducer` signs the admission.
    pub fn admit(
        &mut self,
        introducer: &Identity,
        certificate: &[u8],
        name: &str,
        address: Option<SocketAddrV4>,
    ) -> io::Result<()> {
        let id = fingerprint(certificate);
        if !self.members.contains_key(&id) && self.members.len() >= MAX_ENTRIES {
            return Err(io::Error::other("the group is full"));
        }
        let revision = self
            .members
            .get(&id)
            .map_or(1, |member| member.revision.saturating_add(1));
        let admission = introducer.sign(&admission_statement(&id, revision))?;
        let member = Member {
            name: name.to_string(),
            certificate: to_hex(certificate),
            revision,
            removed: false,
            admitted_by: introducer.id(),
            admission: to_hex(&admission),
            address,
        };
        self.members.insert(id, member);
        Ok(())
    }

    /// Mark a computer as removed. Returns whether it was an active member.
    pub fn remove(&mut self, id: &str) -> bool {
        match self.members.get_mut(id) {
            Some(member) if !member.removed => {
                member.removed = true;
                member.revision = member.revision.saturating_add(1);
                true
            }
            _ => false,
        }
    }

    /// The member with this ID, when it was not removed.
    pub fn active(&self, id: &str) -> Option<&Member> {
        self.members.get(id).filter(|member| !member.removed)
    }

    /// The active members other than `own`.
    pub fn others<'a>(&'a self, own: &'a str) -> impl Iterator<Item = (&'a String, &'a Member)> {
        self.members
            .iter()
            .filter(move |(id, member)| *id != own && !member.removed)
    }

    /// Take from `other` every entry that is newer than ours. Returns whether anything changed.
    ///
    /// The caller merges only the list of a computer that it already trusts.
    pub fn merge(&mut self, other: &Self) -> bool {
        let mut changed = false;
        let mut entries = self.members.len();
        for (id, theirs) in &other.members {
            if theirs.id().as_ref() != Some(id) || checked_name(&theirs.name).is_none() {
                continue;
            }
            match self.members.get_mut(id) {
                None if entries < MAX_ENTRIES => {
                    entries += 1;
                    self.members.insert(id.clone(), theirs.clone());
                    changed = true;
                }
                None => {}
                Some(ours) if (theirs.revision, theirs.removed) > (ours.revision, ours.removed) => {
                    let known_address = ours.address;
                    *ours = theirs.clone();
                    ours.address = theirs.address.or(known_address);
                    changed = true;
                }
                // An address is a hint only, so it fills a gap but never replaces what we saw.
                Some(ours) if ours.address.is_none() && theirs.address.is_some() => {
                    ours.address = theirs.address;
                    changed = true;
                }
                Some(_) => {}
            }
        }
        changed
    }

    /// Accept a computer we do not know yet, when its list proves that one of our members admitted it.
    ///
    /// This lets two computers connect although the member that paired one of them is switched off.
    pub fn accept_admitted(&mut self, certificate: &[u8], theirs: &Self) -> bool {
        let id = fingerprint(certificate);
        let Some(entry) = theirs.members.get(&id) else {
            return false;
        };
        let known_is_as_new = self
            .members
            .get(&id)
            .is_some_and(|ours| ours.revision >= entry.revision);
        let Some(introducer) = self.active(&entry.admitted_by) else {
            return false;
        };
        let (Some(introducer_certificate), Some(admission)) = (
            from_hex(&introducer.certificate),
            from_hex(&entry.admission),
        ) else {
            return false;
        };
        let proven = !entry.removed
            && !known_is_as_new
            && self.members.len() < MAX_ENTRIES
            && entry.id().as_ref() == Some(&id)
            && checked_name(&entry.name).is_some()
            && verify(
                &introducer_certificate,
                &admission_statement(&id, entry.revision),
                &admission,
            );
        if proven {
            self.members.insert(id, entry.clone());
        }
        proven
    }
}
