# Spec LINK.1: Pairing and the encrypted connection

- **Owning plan:** [LINK.1](../PLAN.md#link1--pairing-and-the-encrypted-connection).
- **Branch:** `feat/link-1-pairing`.
- **Decisions approved:** 2026-12-30: LK1 to LK18, and the dependency list below.

## Goal

Two computers pair when the user confirms the same number on both. The paired computers then connect to each other with encryption, and they keep one group.

## Design

[The protocol](../PROTOCOL.md) holds the design.

## Dependencies

| Crate | Use | License |
| :--- | :--- | :--- |
| `tokio` | Connections and timers | MIT |
| `rustls`, `tokio-rustls`, `rustls-webpki` | TLS and signature checks | Apache-2.0, MIT or ISC |
| `ring` | Hashes, random numbers and signatures | Apache-2.0 and ISC |
| `rcgen` | Certificates | MIT or Apache-2.0 |
| `serde`, `serde_json` | Messages and files | MIT or Apache-2.0 |
| `clap` | Command line | MIT or Apache-2.0 |
| `tempfile` (tests only) | Temporary folders | MIT or Apache-2.0 |

## Out of scope

Passing messages between applications, login start, finding computers, installers, releases and app screens.

## Checks

Tests in `tests/` pair real computers on the loopback address and cover the refusals, the single attempt, the group, removal, leaving and the commands. CI passes on Ubuntu, Linux ARM64 and Windows.
