# Investment Analysis Link

Investment Analysis Link connects the computers of one user on their local network. It is part of the [Investment Analysis Suite](https://github.com/PeterPontbriand/investment-analysis-suite).

Nothing is released yet. The link pairs computers and encrypts the connection between them. It does not pass messages between applications yet; the [plan](docs/PLAN.md) gives the order.

## What it does

- Two computers show the same 6-digit number. You confirm it on both. You type no code.
- A computer that joins one paired computer is paired with all of them.
- Each computer keeps its own key. The key never leaves that computer.
- The link uses private network addresses only. It opens nothing to the internet.
- It holds no analysis, no user data and no model.

## Run it from source

You need [Rust](https://rustup.rs/). Cargo installs the pinned release by itself.

```text
cargo run -- add                 on one computer
cargo run -- join 192.168.1.20   on the other computer, with the address that "add" shows
cargo run -- serve               on each computer, so that the others can reach it
cargo run -- list                show the paired computers
cargo run -- check               ask each paired computer whether it answers
cargo run -- remove NAME         remove a computer
cargo run -- leave               remove this computer from the group
```

A system firewall may ask you once to let `ian-link` accept connections. Allow it for private networks.

The link keeps its files in `%LOCALAPPDATA%\InvestmentAnalysis\Link` on Windows and in `~/.local/share/investment-analysis-link` on Linux. `IAN_LINK_DATA_DIR` names another folder.

## Documents

- [Plan](docs/PLAN.md)
- [Protocol](docs/PROTOCOL.md)
- [Rules for contributors and agents](AGENTS.md)

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
