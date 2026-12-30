# Investment Analysis Link repository instructions

These rules apply to contributors and agents who write, review, test or document this repository. The plan is [docs/PLAN.md](docs/PLAN.md). The shared rules of the Suite, version 3, are in its [shared rules](https://github.com/PeterPontbriand/investment-analysis-suite/blob/main/docs/shared-rules/SHARED_RULES.md).

## Project boundaries

- This repository owns Investment Analysis Link. It pairs computers, encrypts the connection, finds the computers and passes messages between applications.
- The link holds no analysis, no user data and no model. It does not store or log the content that it passes.
- The link uses private network addresses only. It opens nothing to the internet.
- No other application listens on the network. Each application still decides who may connect to it. Pairing opens no application.
- Planning of other applications stays out of this repository. A document here may describe another application only as an external client or server, with a link to that application's documents.

## Security rules

- A private key never leaves its computer. No message, log or error text holds one.
- A computer gets nothing from the link before the program has checked its certificate against the group. The one exception is a pairing, which a user must have opened.
- Each pairing shows its number to one computer only. A change to the exchange keeps this rule, and [the protocol](docs/PROTOCOL.md) changes with the code.
- Text that another computer sends is untrusted. Check it before the program stores or shows it.
- Every message has a size limit, and every wait has a time limit.
- A test uses the loopback address only. No test opens a port to the network.

## Code rules

- Rust is pinned in `rust-toolchain.toml` to an exact stable release with `rustfmt` and `clippy`. There is no `unsafe`. Production code has no `unwrap`, `expect` or `panic`.
- Add or upgrade a dependency, and change `Cargo.lock`, only with the project owner's approval. Dependencies carry permissive licenses (MIT, BSD, Apache-2.0, ISC, Unicode).
- Before a push, run `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` and `python3 scripts/check_links.py`.
- CI runs the same checks on Ubuntu, Linux ARM64 and Windows. macOS is a preview platform, so its check is advisory: it runs after a push to `main`, holds no merge and no release, and is not re-run.
- Never add AI or tool attribution anywhere. No outside code is accepted until the contributor license agreement exists.
- Dependabot pull requests are never merged. Reapply the bump on a project branch.
- Pull requests are squash-merged with titles in the form `type(scope): description`. The project owner merges every pull request.

## Writing style

Write in STE-style: a plain style based on Simplified Technical English (ASD-STE100), without its controlled dictionary. These rules apply to documentation, plans, decision lists, pull request and issue texts, and messages to the project owner. They do not apply to code identifiers, command names, file paths or quoted error text.

- Keep each sentence short.
- Use the active voice.
- Give one action in each sentence.
- Use one term for one concept. A "computer" is one running link with its own key. The "group" is the set of paired computers.
- Explain a technical term where it first appears, or link to its definition.
- Keep every necessary condition, exception and statement of uncertainty.

Write "project owner", not a person's name, in documents and in pull request and issue texts.

## Interface text

Text that a user reads (command output, help and messages) is written for a user who is not technical. Write sentences that read naturally and stay concise. Use the active voice. Never write about "the app" in the third person.
