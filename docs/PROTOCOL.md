# Protocol

How two links talk to each other. The code is the authority for message field names ([`wire.rs`](../src/wire.rs)).

## Computers and keys

- Each computer makes its own ECDSA P-256 key and a self-signed certificate. The key never leaves the computer.
- The ID of a computer is the SHA-256 of its certificate.
- No authority signs a certificate. A computer trusts only the certificates of its group.

## Connections

- TCP over private IPv4 addresses (`10/8`, `172.16/12`, `192.168/16`, `169.254/16`), port 49330. The link drops any other connection before TLS.
- TLS 1.3 only. Both sides present their certificate and prove that they hold its key. The handshake accepts any certificate; the program then decides by the ID.
- Each message is a four-byte length and then JSON, at most 256 KiB.
- A computer listens only while "Add a computer" is open, while it joins, or while it is paired.

## Pairing

The host is the computer that adds. The joiner is the computer that joins. The whole exchange uses one connection.

| Step | From | Message | Content |
| :--- | :--- | :--- | :--- |
| 1 | Joiner | `pair_commit` | Hash of the joiner's random value and name |
| 2 | Host | `pair_challenge` | Hash of the host's random value and name |
| 3 | Joiner | `pair_reveal` | The joiner's value, name and port |
| 4 | Host | `pair_reveal` | The host's value, name and port |
| 5 | Both | `pair_decision` | The answer of each user |
| 6 | Host | `pair_welcome` | The group, with the joiner in it |

- Each side checks the other's values against the hash that it got first. Neither side can choose its value after it sees the other value.
- Both sides compute a 6-digit number from both certificates, both values and both names. A computer in between presents its own certificate, so the two numbers differ, except once in a million.
- The host accepts step 3 from one computer for each "Add a computer". It then closes the window, whatever the answers are. So nobody can try again and again until a number matches.
- "Add a computer" closes after 10 minutes.
- Nothing is stored unless both users confirm.

## The group

Each computer keeps the whole group: for each computer a name, a certificate, a revision, a removed flag, the last address, and an admission. The admission is the signature of the member that added the computer, over the computer's ID and revision.

- Two members exchange their groups with `sync` and `sync_reply`: at the start of the service, every 60 seconds and after a change.
- For each computer, the higher revision wins. At equal revisions a removal wins.
- A member accepts an unknown computer when that computer's group holds an admission signed by a member. So two computers can connect although the member that paired one of them is off.
- A computer takes a group only from a member.

## Removal

- `remove` marks the computer as removed and tells every member, the removed one included.
- A member that did not hear of the removal yet still accepts the removed computer. It learns of the removal when it next connects to a member that knows it.
- A removed computer that asks a member gets `refused`. It then forgets the group.
- A removed computer can be added again with a new pairing.
- A computer that leaves tells the others and forgets the group.

## Limits

- Any member can add a computer. So a member that is taken over can add more computers until you remove it.
- A member that did not hear of a removal can add the computer again. The removal then wins when the members meet. Add the computer once more.
- A computer finds another by its last address. Until the link finds computers by itself, a computer whose address changed is found again when it connects first.
- The TLS library's `ring` provider has no post-quantum key exchange.

## Passing connections

A computer shares a service: a name and a port on that computer. Another computer opens it and gets a local address.

- The local address is on `127.0.0.1`, on a port from 29340. It stays the same until it is closed, also after a restart.
- For each connection to the local address, the link makes one connection to the other computer and sends `connect` with the service's name.
- The other computer checks that the sender is a member and that the service is shared. It connects to the service on `127.0.0.1` only. It answers `service` with the service's port, or with no port.
- Then both links copy the bytes both ways. They read, store and log none of them.
- `find` asks for the port without a connection to the service.
- A member that does not know the sender yet answers `refused`. The sender then sends its group and asks once more.
- A connection closes after 30 minutes with no bytes. A computer passes at most 64 connections at a time.
- A connection closes when a computer is removed or leaves, when the service is no longer shared, or when it is closed where it was opened.
- A computer that leaves the group, or is removed, forgets what it shared and opened.

Every member can reach every shared service. A service that has no access control of its own, such as Ollama, is protected by the pairing only. So the link shares nothing by itself.

## Commands and the service

`ian-link serve` is the service. The other commands talk to it on the loopback address with a token from a private file. This channel is internal: applications do not use it. Without a running service, a command does the work itself.
