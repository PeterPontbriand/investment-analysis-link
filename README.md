# Investment Analysis Link

Investment Analysis Link connects the computers of one user on their local network. It is part of the [Investment Analysis Suite](https://github.com/PeterPontbriand/investment-analysis-suite).

Nothing is released yet. The link pairs computers, encrypts the connection between them and passes the connections of applications. It does not find computers or start by itself yet; the [plan](docs/PLAN.md) gives the order.

## What it does

- Two computers show the same 6-digit number. You confirm it on both. You type no code.
- A computer that joins one paired computer is paired with all of them.
- Each computer keeps its own key. The key never leaves that computer.
- The link uses private network addresses only. It opens nothing to the internet.
- It holds no analysis, no user data and no model.

## Test builds

The [Package workflow](https://github.com/PeterPontbriand/investment-analysis-link/actions/workflows/package.yaml) builds `ian-link` for Windows (x86-64) and Linux (x86-64 and ARM64) after each change to the program on `main`. Open a run and download the file for your system. You must be signed in to GitHub. On Linux, unpack it with `tar -xzf`. These builds are for testing and are not releases.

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
cargo run -- share ollama 11434  let your other computers use a service of this computer
cargo run -- open ollama --on Desk
                                 give that service an address on this computer
```

A system firewall may ask you once to let `ian-link` accept connections. Allow it for private networks.

The link keeps its files in `%LOCALAPPDATA%\InvestmentAnalysis\Link` on Windows and in `~/.local/share/investment-analysis-link` on Linux. `IAN_LINK_DATA_DIR` names another folder.

## Documents

- [Plan](docs/PLAN.md)
- [Protocol](docs/PROTOCOL.md)
- [Commands for applications](docs/COMMANDS.md)
- [Rules for contributors and agents](AGENTS.md)

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
