//! The `ian-link` program: the service and the commands a user types.

use std::io::{BufRead, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tokio::sync::mpsc;

use investment_analysis_link::control::{self, Client, Command, Listed, Reply};
use investment_analysis_link::net::{DEFAULT_PORT, Reach};
use investment_analysis_link::node::{Config, Node};
use investment_analysis_link::pairing::display_number;
use investment_analysis_link::store;

/// Connect your computers on your local network.
#[derive(Parser)]
#[command(name = "ian-link", version)]
struct Arguments {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Run the service, so that your other computers can reach this one.
    Serve,
    /// Add a computer. Then run "join" on the other computer.
    Add {
        /// A name for this computer.
        #[arg(long)]
        name: Option<String>,
    },
    /// Join a computer that is adding a computer.
    Join {
        /// The address that the other computer shows.
        address: Ipv4Addr,
        /// The port, when the other computer shows one.
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// A name for this computer.
        #[arg(long)]
        name: Option<String>,
    },
    /// Show your paired computers.
    List,
    /// Ask each paired computer whether it answers.
    Check,
    /// Remove a paired computer.
    Remove {
        /// Its name, or the start of its ID.
        computer: String,
    },
    /// Remove this computer from your paired computers.
    Leave,
}

fn default_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| {
            let output = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(output.stdout).ok()
        })
        .and_then(|name| investment_analysis_link::roster::checked_name(&name))
        .unwrap_or_else(|| "Computer".to_string())
}

fn config(folder: std::path::PathBuf) -> Config {
    Config {
        folder,
        reach: Reach::LocalNetwork,
        port: DEFAULT_PORT,
        name: default_name(),
    }
}

/// Where the replies of a command come from: the running service, or this process when none runs.
enum Source {
    Service(Client),
    Own {
        replies: mpsc::Receiver<Reply>,
        answers: mpsc::Sender<bool>,
    },
}

impl Source {
    async fn reply(&mut self) -> Option<Reply> {
        match self {
            Self::Service(client) => client.reply().await.ok(),
            Self::Own { replies, .. } => replies.recv().await,
        }
    }

    async fn answer(&mut self, accept: bool) -> std::io::Result<()> {
        match self {
            Self::Service(client) => client.answer(accept).await,
            Self::Own { answers, .. } => answers.send(accept).await.map_err(std::io::Error::other),
        }
    }
}

async fn ask() -> bool {
    let line = tokio::task::spawn_blocking(|| {
        print!("Do both computers show this number? Type yes or no: ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok::<_, std::io::Error>(line)
    })
    .await;
    matches!(line, Ok(Ok(line)) if line.trim().eq_ignore_ascii_case("yes"))
}

fn print_computers(computers: &[Listed]) {
    for computer in computers {
        let note = match (computer.this, computer.reached) {
            (true, _) => " (this computer)",
            (false, Some(true)) => " (answers)",
            (false, Some(false)) => " (does not answer)",
            (false, None) => "",
        };
        let id = computer.id.get(..12).unwrap_or(&computer.id);
        println!("{}  {}{note}", id, computer.name);
    }
}

/// Show each reply of a command. Returns whether the command succeeded.
async fn follow(mut source: Source) -> bool {
    while let Some(reply) = source.reply().await {
        match reply {
            Reply::Waiting { address } => {
                println!("On the other computer, run:");
                if address.port() == DEFAULT_PORT {
                    println!("  ian-link join {}", address.ip());
                } else {
                    println!("  ian-link join {} --port {}", address.ip(), address.port());
                }
                println!("Waiting for up to 10 minutes.");
            }
            Reply::Number { number, name } => {
                println!(
                    "Pairing with \"{name}\". Number: {}",
                    display_number(&number)
                );
                // The pairing can have ended while the user read the number. The next reply says why.
                let _ = source.answer(ask().await).await;
            }
            Reply::Joined { name } => {
                println!("Paired with \"{name}\".");
                if matches!(source, Source::Own { .. }) {
                    println!(
                        "Run \"ian-link serve\" so that your other computers can reach this one."
                    );
                }
                return true;
            }
            Reply::Computers { computers } => {
                print_computers(&computers);
                return true;
            }
            Reply::Removed { name } => {
                println!("Removed \"{name}\".");
                return true;
            }
            Reply::Left => {
                println!("This computer is no longer paired.");
                return true;
            }
            Reply::Failed { message } => {
                eprintln!("{message}");
                return false;
            }
        }
    }
    eprintln!("The command did not finish.");
    false
}

async fn run(action: Action) -> Result<bool, Box<dyn std::error::Error>> {
    let folder = store::data_dir()?;
    store::create_private_dir(&folder)?;
    let lock = store::try_lock(&folder)?;
    let command = match action {
        Action::Serve => {
            let Some(_lock) = lock else {
                eprintln!("The service already runs.");
                return Ok(false);
            };
            let node = Node::open(config(folder.clone()))?;
            let commands = control::serve(node.clone(), &folder).await?;
            println!("The link runs. Press Ctrl+C to stop it.");
            tokio::select! {
                result = node.serve() => result?,
                result = tokio::signal::ctrl_c() => result?,
            }
            commands.abort();
            node.stop().await;
            return Ok(true);
        }
        Action::Add { name } => Command::Add { name },
        Action::Join {
            address,
            port,
            name,
        } => Command::Join {
            address: SocketAddrV4::new(address, port),
            name,
        },
        Action::List => Command::List,
        Action::Check => Command::Check,
        Action::Remove { computer } => Command::Remove { computer },
        Action::Leave => Command::Leave,
    };
    // The lock is held until the command ends, so only one process changes the data.
    let source = if lock.is_some() {
        let node = Node::open(config(folder))?;
        let (replies_in, replies) = mpsc::channel(4);
        let (answers, answers_out) = mpsc::channel(1);
        tokio::spawn(control::run(node, command, replies_in, answers_out));
        Source::Own { replies, answers }
    } else {
        Source::Service(Client::send(&folder, command).await?)
    };
    Ok(follow(source).await)
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Arguments::parse().action).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("The link failed: {error}");
            ExitCode::FAILURE
        }
    }
}
