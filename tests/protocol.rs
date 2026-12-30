//! The pairing number and the group's merge and admission rules.

// A test fails by panicking.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::net::Ipv4Addr;

use investment_analysis_link::identity::Identity;
use investment_analysis_link::net::Reach;
use investment_analysis_link::pairing::{
    Party, Side, commitment, comparison_number, display_number,
};
use investment_analysis_link::roster::{Roster, checked_name};

fn identity() -> (Identity, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    (Identity::load_or_create(folder.path()).unwrap(), folder)
}

#[test]
fn a_computer_in_between_gives_another_number() {
    let party = |certificate: &'static [u8]| Party {
        certificate,
        nonce: b"0123456789abcdef",
        name: "Desk",
    };
    let direct = comparison_number(&party(b"host"), &party(b"joiner"));
    let between = comparison_number(&party(b"other"), &party(b"joiner"));
    assert_ne!(direct, between);
    assert_eq!(display_number("004205"), "004 205");
}

#[test]
fn a_commitment_binds_the_side_the_value_and_the_name() {
    let base = commitment(Side::Host, b"value", "Desk");
    assert_ne!(base, commitment(Side::Joiner, b"value", "Desk"));
    assert_ne!(base, commitment(Side::Host, b"other", "Desk"));
    assert_ne!(base, commitment(Side::Host, b"value", "Box"));
}

#[test]
fn names_that_change_how_text_reads_are_refused() {
    assert_eq!(checked_name("  Desk \n").as_deref(), Some("Desk"));
    for name in ["", "a\u{1b}[2Jb", "a\u{202e}b", &"x".repeat(65)] {
        assert_eq!(checked_name(name), None, "{name:?}");
    }
}

#[test]
fn a_removal_wins_until_the_computer_is_added_again() {
    let (a, _a) = identity();
    let (b, _b) = identity();
    let mut first = Roster::alone(&a, "Desk").unwrap();
    first.admit(&a, b.certificate(), "Laptop", None).unwrap();
    let stale = first.clone();
    assert!(first.remove(&b.id()));
    assert!(
        !first.merge(&stale),
        "an older entry does not bring a computer back"
    );
    let mut second = stale.clone();
    assert!(second.merge(&first));
    assert!(second.active(&b.id()).is_none());
    second.admit(&a, b.certificate(), "Laptop", None).unwrap();
    assert!(first.merge(&second));
    assert!(first.active(&b.id()).is_some());
}

#[test]
fn only_an_admission_signed_by_a_member_is_accepted() {
    let (a, _a) = identity();
    let (b, _b) = identity();
    let (stranger, _s) = identity();
    let mut known = Roster::alone(&a, "Desk").unwrap();

    let mut forged = Roster::alone(&stranger, "Stranger").unwrap();
    forged
        .admit(&stranger, b.certificate(), "Laptop", None)
        .unwrap();
    assert!(!known.accept_admitted(b.certificate(), &forged));
    // The stranger names a member as the one that admitted the computer, but cannot sign as that member.
    forged.members.get_mut(&b.id()).unwrap().admitted_by = a.id();
    assert!(!known.accept_admitted(b.certificate(), &forged));

    let mut real = known.clone();
    real.admit(&a, b.certificate(), "Laptop", None).unwrap();
    assert!(!known.accept_admitted(stranger.certificate(), &real));
    assert!(known.accept_admitted(b.certificate(), &real));
    assert!(known.remove(&b.id()));
    assert!(
        !known.accept_admitted(b.certificate(), &real),
        "a removed computer cannot come back by itself"
    );
}

#[test]
fn only_local_network_addresses_are_allowed() {
    let local = Reach::LocalNetwork;
    for address in [
        [10, 0, 0, 5],
        [172, 16, 1, 1],
        [192, 168, 1, 20],
        [169, 254, 3, 4],
    ] {
        assert!(local.allows(Ipv4Addr::from(address)));
    }
    for address in [
        [8, 8, 8, 8],
        [127, 0, 0, 1],
        [0, 0, 0, 0],
        [100, 64, 0, 1],
        [224, 0, 0, 1],
    ] {
        assert!(!local.allows(Ipv4Addr::from(address)));
    }
}
