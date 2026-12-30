//! The `ian-link` program: the service and the commands a user types.

use std::io::{BufRead, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde::Serialize;
use tokio::sync::mpsc;

use investment_analysis_link::control::{self, Client, Command, Listed, Open, Reply, Shared};
use investment_analysis_link::net::{DEFAULT_PORT, Reach};
use investment_analysis_link::node::{Config, FIRST_LOCAL_PORT, Failure, Node};
use investment_analysis_link::pairing::display_number;
use investment_analysis_link::store;

/// Connect your computers on your local network.
#[derive(Parser)]
#[command(name = "ian-link", version)]
struct Arguments {
    /// Answer with JSON, for another program.
    #[arg(long, global = true)]
    json: bool,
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
    /// Show your paired computers and the services.
    List,
    /// Let your paired computers use a service of this computer.
    Share {
        /// A name for it: lower-case letters, digits and hyphens.
        service: String,
        /// The port it listens on, on this computer.
        port: u16,
    },
    /// Stop sharing a service.
    Unshare {
        /// The service's name.
        service: String,
    },
    /// Give a service of another computer an address on this one.
    Open {
        /// The service's name.
        service: String,
        /// The computer's name, or the start of its ID.
        #[arg(long = "on")]
        computer: String,
    },
    /// Take that address back.
    Close {
        /// The service's name.
        service: String,
        /// The computer's name, or the start of its ID.
        #[arg(long = "on")]
        computer: String,
    },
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
        first_local_port: FIRST_LOCAL_PORT,
        idle: Duration::from_secs(30 * 60),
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

fn print_services(computers: &[Listed], shared: &[Shared], opened: &[Open]) {
    if !shared.is_empty() {
        println!("Shared by this computer:");
        for service in shared {
            println!("  {} (port {})", service.service, service.port);
        }
    }
    if !opened.is_empty() {
        println!("Open here:");
        for service in opened {
            let name = computers
                .iter()
                .find(|computer| computer.id == service.computer)
                .map_or(service.computer.as_str(), |computer| computer.name.as_str());
            println!("  {} on {name}: {}", service.service, service.address);
        }
    }
}

/// The shape of the JSON answers. A change that only adds fields keeps the number.
#[derive(Serialize)]
struct Answer<'a> {
    schema_version: u32,
    #[serde(flatten)]
    reply: &'a Reply,
}

/// Print a reply as one line of JSON. Returns whether the command succeeded.
fn print_json(reply: &Reply) -> bool {
    let answer = Answer {
        schema_version: 1,
        reply,
    };
    match serde_json::to_string(&answer) {
        Ok(line) => println!("{line}"),
        Err(error) => eprintln!("The link failed: {error}"),
    }
    !matches!(reply, Reply::Failed { .. })
}

/// Show each reply of a command. Returns whether the command succeeded.
async fn follow(mut source: Source, json: bool) -> bool {
    while let Some(reply) = source.reply().await {
        // A pairing needs a user, so it is never only JSON.
        if json
            && !matches!(
                reply,
                Reply::Waiting { .. } | Reply::Number { .. } | Reply::Joined { .. }
            )
        {
            return print_json(&reply);
        }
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
            Reply::Computers {
                computers,
                shared,
                opened,
            } => {
                print_computers(&computers);
                print_services(&computers, &shared, &opened);
                return true;
            }
            Reply::Sharing { service, port } => {
                match port {
                    Some(_) => println!("Your paired computers can now use \"{service}\"."),
                    None => println!("\"{service}\" is no longer shared."),
                }
                return true;
            }
            Reply::Opened {
                address,
                host,
                reached,
            } => {
                println!("Address: {address}");
                println!("Host header: {host}");
                if !reached {
                    println!("That computer does not answer now.");
                }
                return true;
            }
            Reply::Closed => {
                println!("Closed.");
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
            Reply::Failed { message, .. } => {
                eprintln!("{message}");
                return false;
            }
        }
    }
    eprintln!("The command did not finish.");
    false
}

async fn run(action: Action, json: bool) -> Result<bool, Box<dyn std::error::Error>> {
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
        Action::Share { service, port } => Command::Share { service, port },
        Action::Unshare { service } => Command::Unshare { service },
        Action::Open { service, computer } => Command::Open { service, computer },
        Action::Close { service, computer } => Command::Close { service, computer },
        Action::Check => Command::Check,
        Action::Remove { computer } => Command::Remove { computer },
        Action::Leave => Command::Leave,
    };
    // A shared or opened service works only while the service runs.
    if lock.is_some() && matches!(command, Command::Share { .. } | Command::Open { .. }) {
        let reply = control::failed(&Failure::NotRunning);
        if json {
            return Ok(print_json(&reply));
        }
        eprintln!("{}", Failure::NotRunning);
        return Ok(false);
    }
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
    Ok(follow(source, json).await)
}

#[tokio::main]
async fn main() -> ExitCode {
    let arguments = Arguments::parse();
    match run(arguments.action, arguments.json).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("The link failed: {error}");
            ExitCode::FAILURE
        }
    }
}
