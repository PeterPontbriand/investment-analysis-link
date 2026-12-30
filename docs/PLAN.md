# Investment Analysis Link plan

## At a glance

- Investment Analysis Link connects the computers of one user on their local network.
- It pairs computers, encrypts the connection, finds the computers and passes messages between applications.
- It holds no analysis, no user data and no model. It opens nothing to the internet. It adds no phone support.
- It is one Rust program with no other runtime, open source under Apache-2.0.
- The Suite's [direction record](https://github.com/PeterPontbriand/investment-analysis-suite/blob/main/docs/DIRECTION.md) names the application and its limits.

| Unit | Scope | Status | Completed |
| :--- | :--- | :--- | :--- |
| LINK.1 | [Pairing and the encrypted connection](#link1--pairing-and-the-encrypted-connection) | Complete | 2026-12-30 |
| LINK.2 | [Passing messages between applications](#link2--passing-messages-between-applications) | Next | |
| LINK.3 | [Finding computers and login start](#link3--finding-computers-and-login-start) | Planned | |

## LINK.1 — Pairing and the encrypted connection

- **Problem:** two computers of one user cannot trust each other.
- **Decision:** the user confirms one number on both. Each computer keeps its own key. A computer that joins one member is paired with the whole group.
- **Scope:** the identity, the pairing, the group, removal, the encrypted connection, the service and the commands.
- **Branch:** `feat/link-1-pairing`.
- **Detail:** [spec](specs/link-1.md) and [protocol](PROTOCOL.md).

## LINK.2 — Passing messages between applications

- **Problem:** an application on one computer cannot reach an application on another.
- **Decision:** the link gives a front-end application an address on its own computer that leads to the application on the other computer. An application that offers a service tells its local link its name and local port while it runs. Both links pass the requests on, and store and log no content.
- **Scope:** the local interface for applications and the passing of requests, the Assistant's requests to a model on another computer included.
- **Branch:** not started.
- **Detail:** ⚠ no slice plan yet.

## LINK.3 — Finding computers and login start

- **Problem:** the user types an address, and starts the service by hand.
- **Decision:** the link finds computers with `mdns-sd`; typing an address stays as the fallback. The link starts at login, and on Linux it can run with no login.
- **Scope:** discovery, login start and the releases that the Suite installer installs.
- **Branch:** not started.
- **Detail:** ⚠ no slice plan yet.

## Scope limits

- No application other than the link listens on the network.
- The Engine host's role, failover and backups stay in the [Engine](https://github.com/PeterPontbriand/investment-analysis-engine). The Engine reaches the other computer through the link.
- The screens for "Add a computer" and the list of computers belong to the [Suite installer](https://github.com/PeterPontbriand/investment-analysis-suite). A computer with no app window uses the commands.
- Each application still decides who may connect to it. Pairing opens no application.

## Acceptance criteria

- Both computers show the same number, and nothing is paired until the user confirms on both.
- A computer that is not in the group gets nothing.
- A removed computer loses its access, at the latest when it next meets a member.

## Background

The Engine first did pairing itself. On 2026-12-30 the project owner moved pairing, encryption, finding of computers and passing of messages into this separate program. The pairing by number comes from the Engine's unmerged number-comparison design. One change closes a weakness in it: that design let a computer in between ask for new random values until the number matched.

## Appendix A: decisions

Approved by the project owner on 2026-12-30.

- **LK1.** A separate repository and program.
- **LK2.** One Rust program. Each library needs approval in a unit's spec.
- **LK3.** Apache-2.0, public.
- **LK4.** Only paired computers run it. The Suite installer installs it when the user first adds a computer.
- **LK5.** Both computers show the same 6-digit number, and the user confirms on both.
- **LK6.** One group of computers. Each computer keeps its own key. Removing a computer ends its access everywhere it is told, at the latest when the two next meet.
- **LK7.** Private addresses only, encrypted, nothing on the internet. Pairing turns listening on.
- **LK8.** Finding computers with `mdns-sd`. Typing an address is the fallback.
- **LK9.** Applications stay local.
- **LK10.** A local address for each remote application.
- **LK11.** Each application still decides who connects.
- **LK12.** The link also carries the Assistant's requests to a model on another computer.
- **LK13.** The Engine keeps the Engine host. It loses pairing, certificates, discovery and its network port.
- **LK14.** The Engine's pairing code is removed or closed.
- **LK15.** The next Engine release waits for that removal, not for the link.
- **LK16.** The Suite installer installs, updates and removes the link.
- **LK17.** One Suite direction record names the link.
- **LK18.** Order, as amended: the Engine removal, the Suite record, pairing and the encrypted connection, passing messages, the Engine host over the link, discovery and installer screens, then applications and models. The link work comes before any direct connection to a model on another computer.
