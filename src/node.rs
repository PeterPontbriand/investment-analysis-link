//! One computer's link: its identity, its group, pairing and the connections to the other members.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::CertificateDer;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::identity::{Identity, fingerprint, from_hex, to_hex};
use crate::net::Reach;
use crate::pairing::{Party, Side, commitment, comparison_number, new_nonce};
use crate::roster::{Member, Roster, checked_name};
use crate::services::Services;
use crate::tls::Tls;
use crate::wire::{self, Message};

mod forward;
pub use forward::{FIRST_LOCAL_PORT, MAX_STREAMS, Route};

/// How long "Add a computer" stays open, and how long a user has to answer.
pub const PAIRING_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How often the service exchanges the group with the other members.
pub const SYNC_INTERVAL: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_INBOUND: usize = 16;

/// Why a pairing or a change did not happen. The text is what a user reads.
#[derive(Debug)]
pub enum Failure {
    /// The other computer has no open "Add a computer".
    NotAdding,
    /// The user here said that the numbers differ.
    RefusedHere,
    /// The user on the other computer did not accept.
    RefusedThere,
    /// Nobody finished in time.
    Expired,
    /// This computer is already paired.
    AlreadyPaired,
    /// The address is not one of the local network.
    BadAddress,
    /// This computer has no address on a local network.
    NoNetwork,
    /// A pairing is already running here.
    Busy,
    /// No paired computer has this name.
    UnknownComputer,
    /// Several paired computers have this name.
    AmbiguousName,
    /// The name is empty, too long or holds characters that cannot be shown.
    BadName,
    /// The service does not run, and this command needs it.
    NotRunning,
    /// The service is not shared.
    NotShared,
    /// The service of that computer is not open here.
    NotOpen,
    /// The other computer does not answer.
    Unreachable,
    /// The local port that was used before is taken.
    PortTaken,
    /// The limit of services is reached.
    TooMany,
    /// The connection or the data folder failed.
    Io(io::Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::NotAdding => {
                "The other computer is not adding a computer. Start \"add\" there, then try again."
            }
            Self::RefusedHere => "You did not confirm the number, so nothing was paired.",
            Self::RefusedThere => {
                "The other computer did not confirm the number, so nothing was paired."
            }
            Self::Expired => "The time to pair ran out, so nothing was paired.",
            Self::AlreadyPaired => "This computer is already paired. Use \"leave\" first.",
            Self::BadAddress => "Give the other computer's address on your local network.",
            Self::NoNetwork => "This computer has no address on a local network.",
            Self::Busy => "This computer is already pairing. Wait until that ends.",
            Self::UnknownComputer => "No paired computer has that name.",
            Self::AmbiguousName => {
                "Several paired computers have that name. Use the ID that \"list\" shows."
            }
            Self::BadName => "That name cannot be used.",
            Self::NotRunning => "The link does not run. Start it with \"ian-link serve\".",
            Self::NotShared => "No service with that name is shared.",
            Self::NotOpen => "That service is not open here.",
            Self::Unreachable => "That computer does not answer.",
            Self::PortTaken => {
                "Another program uses the local address. Close the service, then open it again."
            }
            Self::TooMany => "Too many services. Remove one first.",
            Self::Io(error) => return write!(formatter, "The link failed: {error}"),
        };
        formatter.write_str(text)
    }
}

impl Failure {
    /// A fixed code that an app can act on.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAdding => "not_adding",
            Self::RefusedHere => "refused_here",
            Self::RefusedThere => "refused_there",
            Self::Expired => "expired",
            Self::AlreadyPaired => "already_paired",
            Self::BadAddress => "bad_address",
            Self::NoNetwork => "no_network",
            Self::Busy => "busy",
            Self::UnknownComputer => "unknown_computer",
            Self::AmbiguousName => "ambiguous_name",
            Self::BadName => "bad_name",
            Self::NotRunning => "not_running",
            Self::NotShared => "not_shared",
            Self::NotOpen => "not_open",
            Self::Unreachable => "unreachable",
            Self::PortTaken => "port_taken",
            Self::TooMany => "too_many",
            Self::Io(_) => "failed",
        }
    }
}

impl std::error::Error for Failure {}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// What happens during a pairing.
#[derive(Debug)]
pub enum PairingEvent {
    /// Both computers now show this number. Send the user's answer.
    Number {
        /// The six digits.
        number: String,
        /// The other computer's name.
        name: String,
        /// Takes `true` when the user says that the numbers are the same.
        answer: oneshot::Sender<bool>,
    },
    /// The computers are paired.
    Joined {
        /// The other computer's name.
        name: String,
    },
    /// Nothing was paired.
    Failed(Failure),
}

/// One computer as `list` and `check` report it.
#[derive(Debug, Clone)]
pub struct Computer {
    /// The computer's ID.
    pub id: String,
    /// The computer's name.
    pub name: String,
    /// Whether it is this computer.
    pub this: bool,
    /// Where it was last reached.
    pub address: Option<SocketAddrV4>,
    /// Whether the last `check` reached it.
    pub reached: Option<bool>,
}

/// How a node is set up.
#[derive(Debug, Clone)]
pub struct Config {
    /// The data folder.
    pub folder: PathBuf,
    /// Which addresses the node accepts.
    pub reach: Reach,
    /// The port to listen on. 0 lets the system choose.
    pub port: u16,
    /// The name of this computer when it has none yet.
    pub name: String,
    /// The first port that the local address of an opened service can get.
    pub first_local_port: u16,
    /// How long an app connection stays open with no bytes.
    pub idle: Duration,
}

struct Window {
    serial: u64,
    events: mpsc::Sender<PairingEvent>,
}

struct State {
    roster: Roster,
    window: Option<Window>,
    windows_opened: u64,
    listener: Option<(u16, JoinHandle<()>)>,
    /// A join is running, so this computer listens to give the other one its port.
    joining: bool,
    services: Services,
    /// The local listeners of opened services, by computer and service: the port and the task.
    forwards: HashMap<(String, String), (u16, JoinHandle<()>)>,
}

/// One computer's link.
pub struct Node {
    config: Config,
    identity: Identity,
    tls: Tls,
    state: Mutex<State>,
    inbound: Arc<Semaphore>,
    streams: Arc<Semaphore>,
    /// Tells every open connection to check again that it is still allowed.
    changed: watch::Sender<()>,
}

/// Stop the listener and wait until its port is free.
async fn stop_listening(state: &mut State) {
    if let Some((_, task)) = state.listener.take() {
        task.abort();
        let _ = task.await;
    }
}

async fn within<T>(limit: Duration, future: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    timeout(limit, future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the other computer did not answer"))?
}

async fn receive<S: AsyncRead + Unpin>(stream: &mut S) -> io::Result<Message> {
    within(MESSAGE_TIMEOUT, wire::read(stream)).await
}

async fn send<S: AsyncWrite + Unpin>(stream: &mut S, message: &Message) -> io::Result<()> {
    within(MESSAGE_TIMEOUT, wire::write(stream, message)).await
}

fn unexpected() -> Failure {
    Failure::Io(io::Error::new(
        io::ErrorKind::InvalidData,
        "the other computer sent something unexpected",
    ))
}

/// Exchange the two users' answers. Succeeds only when both said yes.
async fn agree<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    answer: oneshot::Receiver<bool>,
) -> Result<(), Failure> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let exchange = async {
        // The read future is not safe to cancel, so it lives across the user's answer.
        let theirs = wire::read::<_, Message>(&mut reader);
        tokio::pin!(theirs);
        tokio::pin!(answer);
        let mut mine = None;
        let mut confirmed = false;
        while mine.is_none() || !confirmed {
            tokio::select! {
                answered = &mut answer, if mine.is_none() => {
                    let accept = answered.unwrap_or(false);
                    send(&mut writer, &Message::PairDecision { accept }).await?;
                    if !accept {
                        // Read until the other side ends, so that closing does not discard our answer.
                        if !confirmed {
                            let _ = timeout(CONNECT_TIMEOUT, &mut theirs).await;
                        }
                        return Err(Failure::RefusedHere);
                    }
                    mine = Some(accept);
                }
                message = &mut theirs, if !confirmed => {
                    match message? {
                        Message::PairDecision { accept: true } => confirmed = true,
                        _ => return Err(Failure::RefusedThere),
                    }
                }
            }
        }
        Ok(())
    };
    timeout(PAIRING_WINDOW, exchange)
        .await
        .map_err(|_| Failure::Expired)?
}

impl Node {
    /// Open the data folder. The caller holds the folder's lock.
    pub fn open(config: Config) -> io::Result<Arc<Self>> {
        crate::store::create_private_dir(&config.folder)?;
        let identity = Identity::load_or_create(&config.folder)?;
        let roster = Roster::load(&config.folder, &identity, &config.name)?;
        roster.save(&config.folder)?;
        let tls = Tls::new(&identity)?;
        let state = State {
            roster,
            window: None,
            windows_opened: 0,
            listener: None,
            joining: false,
            services: Services::load(&config.folder)?,
            forwards: HashMap::new(),
        };
        Ok(Arc::new(Self {
            config,
            identity,
            tls,
            state: Mutex::new(state),
            inbound: Arc::new(Semaphore::new(MAX_INBOUND)),
            streams: Arc::new(Semaphore::new(MAX_STREAMS)),
            changed: watch::Sender::new(()),
        }))
    }

    /// This computer's ID.
    pub fn id(&self) -> String {
        self.identity.id()
    }

    /// The port this computer listens on now, when it listens.
    pub async fn port(&self) -> Option<u16> {
        self.state
            .lock()
            .await
            .listener
            .as_ref()
            .map(|(port, _)| *port)
    }

    fn save(&self, roster: &Roster) -> io::Result<()> {
        roster.save(&self.config.folder)?;
        self.changed.send_replace(());
        Ok(())
    }

    fn name_in(&self, roster: &Roster) -> String {
        roster
            .members
            .get(&self.id())
            .map_or_else(|| self.config.name.clone(), |member| member.name.clone())
    }

    /// Forget the group. This computer keeps its key and its name.
    fn reset(&self, state: &mut State) -> io::Result<()> {
        let name = self.name_in(&state.roster);
        state.roster = Roster::alone(&self.identity, &name)?;
        // A later group gets nothing that was shared with this one.
        state.services = Services::default();
        state.services.save(&self.config.folder)?;
        self.save(&state.roster)
    }

    /// Give this computer a name. Only a computer that is not paired can change its name.
    fn rename_if_alone(&self, state: &mut State, name: Option<&str>) -> Result<(), Failure> {
        let Some(name) = name else { return Ok(()) };
        let name = checked_name(name).ok_or(Failure::BadName)?;
        if state.roster.others(&self.id()).next().is_none() {
            state.roster = Roster::alone(&self.identity, &name)?;
            self.save(&state.roster)?;
        }
        Ok(())
    }

    /// Listen when a window is open or the computer is paired, and only then.
    async fn update_listener(self: &Arc<Self>, state: &mut State) -> io::Result<()> {
        self.prune_forwards(state).await?;
        let paired = state.roster.others(&self.id()).next().is_some();
        let needed = paired || state.window.is_some() || state.joining;
        if !needed {
            stop_listening(state).await;
            return Ok(());
        }
        if state.listener.is_none() {
            let listener =
                TcpListener::bind((self.config.reach.listen_address(), self.config.port)).await?;
            let port = listener.local_addr()?.port();
            let task = tokio::spawn(Arc::clone(self).accept_connections(listener));
            state.listener = Some((port, task));
        }
        Ok(())
    }

    /// Start or stop listening to match the group.
    pub async fn listen_as_needed(self: &Arc<Self>) -> io::Result<()> {
        let mut state = self.state.lock().await;
        self.update_listener(&mut state).await
    }

    /// Stop listening and close any open window.
    pub async fn stop(&self) {
        let mut state = self.state.lock().await;
        state.window = None;
        stop_listening(&mut state).await;
        for (_, (_, task)) in state.forwards.drain() {
            task.abort();
            let _ = task.await;
        }
        self.changed.send_replace(());
    }

    /// Boxed, because a connection can start or stop the listener, which would make the future's type contain itself.
    fn accept_connections(
        self: Arc<Self>,
        listener: TcpListener,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(self.accept_loop(listener))
    }

    async fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                sleep(Duration::from_millis(200)).await;
                continue;
            };
            // A connection from or to an address outside the local network is dropped before TLS.
            let local = stream
                .local_addr()
                .ok()
                .and_then(|local| self.config.reach.accept(local));
            let (Some(_), Some(peer)) = (local, self.config.reach.accept(peer)) else {
                continue;
            };
            let Ok(permit) = Arc::clone(&self.inbound).try_acquire_owned() else {
                continue;
            };
            let node = Arc::clone(&self);
            tokio::spawn(async move {
                // A failed connection needs no report: the other computer gets its own error.
                let _ = node.answer(stream, *peer.ip(), permit).await;
            });
        }
    }

    async fn answer(
        self: Arc<Self>,
        stream: TcpStream,
        ip: Ipv4Addr,
        permit: OwnedSemaphorePermit,
    ) -> Result<(), Failure> {
        let (mut stream, certificate) = within(CONNECT_TIMEOUT, self.tls.accept(stream)).await?;
        let request = receive(&mut stream).await?;
        match request {
            Message::Find { service } => {
                let peer = fingerprint(&certificate);
                self.answer_service(stream, &peer, &service, false).await
            }
            Message::Connect { service } => {
                // A passed connection lasts long. It counts against its own limit.
                drop(permit);
                let peer = fingerprint(&certificate);
                self.answer_service(stream, &peer, &service, true).await
            }
            Message::PairCommit { commitment } => {
                self.host_pairing(stream, certificate, ip, commitment).await
            }
            Message::Sync { port, roster } => {
                let reply = self
                    .answer_sync(&certificate, SocketAddrV4::new(ip, port), &roster)
                    .await?;
                send(&mut stream, &reply).await?;
                // Wait for the other side to close, so the reply is not lost.
                let _ = receive(&mut stream).await;
                Ok(())
            }
            _ => Err(unexpected()),
        }
    }

    async fn answer_sync(
        self: &Arc<Self>,
        certificate: &CertificateDer<'_>,
        address: SocketAddrV4,
        theirs: &Roster,
    ) -> Result<Message, Failure> {
        let peer = fingerprint(certificate);
        let mut state = self.state.lock().await;
        let trusted = state.roster.active(&peer).is_some()
            || state.roster.accept_admitted(certificate, theirs);
        if !trusted {
            let removed = state
                .roster
                .members
                .get(&peer)
                .is_some_and(|member| member.removed);
            return Ok(Message::Refused { removed });
        }
        state.roster.merge(theirs);
        if let Some(member) = state.roster.members.get_mut(&peer) {
            member.address = Some(address);
        }
        let reply = Message::SyncReply {
            roster: state.roster.clone(),
        };
        if state.roster.active(&self.id()).is_none() {
            self.reset(&mut state)?;
        } else {
            self.save(&state.roster)?;
        }
        self.update_listener(&mut state).await?;
        Ok(reply)
    }

    async fn port_to_announce(&self) -> u16 {
        self.port().await.unwrap_or(self.config.port)
    }

    /// Send a group to one computer and return its answer.
    async fn tell(
        &self,
        id: &str,
        address: Option<SocketAddrV4>,
        roster: Roster,
    ) -> Result<Message, Failure> {
        let address = address
            .filter(|address| self.config.reach.allows(*address.ip()))
            .ok_or(Failure::BadAddress)?;
        let port = self.port_to_announce().await;
        let stream = within(CONNECT_TIMEOUT, TcpStream::connect(address)).await?;
        let (mut stream, certificate) = within(CONNECT_TIMEOUT, self.tls.connect(stream)).await?;
        // Another computer can hold the address now. It gets nothing from us.
        if fingerprint(&certificate) != id {
            return Err(Failure::UnknownComputer);
        }
        send(&mut stream, &Message::Sync { port, roster }).await?;
        Ok(receive(&mut stream).await?)
    }

    /// Exchange the group with one computer. Fails when it does not answer or does not know us.
    pub async fn sync_with(self: &Arc<Self>, id: &str) -> Result<(), Failure> {
        let (address, mine) = {
            let state = self.state.lock().await;
            let address = state
                .roster
                .members
                .get(id)
                .and_then(|member| member.address);
            (address, state.roster.clone())
        };
        let reply = self.tell(id, address, mine).await?;
        let mut state = self.state.lock().await;
        match reply {
            Message::SyncReply { roster } => {
                // The group can have changed while we waited.
                if state.roster.members.contains_key(id) {
                    state.roster.merge(&roster);
                }
                if state.roster.active(&self.id()).is_none() {
                    self.reset(&mut state)?;
                } else {
                    self.save(&state.roster)?;
                }
                self.update_listener(&mut state).await?;
                Ok(())
            }
            Message::Refused { removed } => {
                if removed && state.roster.active(id).is_some() {
                    self.reset(&mut state)?;
                    self.update_listener(&mut state).await?;
                }
                Err(Failure::UnknownComputer)
            }
            _ => Err(unexpected()),
        }
    }

    async fn sync_each(self: &Arc<Self>, ids: Vec<String>) -> Vec<(String, bool)> {
        let tasks: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let node = Arc::clone(self);
                tokio::spawn(async move {
                    let reached = node.sync_with(&id).await.is_ok();
                    (id, reached)
                })
            })
            .collect();
        let mut results = Vec::new();
        for task in tasks {
            if let Ok(result) = task.await {
                results.push(result);
            }
        }
        results
    }

    async fn other_ids(&self) -> Vec<String> {
        let state = self.state.lock().await;
        state
            .roster
            .others(&self.id())
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Exchange the group with every other member.
    pub async fn sync_all(self: &Arc<Self>) -> Vec<(String, bool)> {
        let ids = self.other_ids().await;
        self.sync_each(ids).await
    }

    /// The paired computers, this one first.
    pub async fn computers(&self) -> Vec<Computer> {
        let state = self.state.lock().await;
        let own = self.id();
        let describe = |id: &String, member: &Member| Computer {
            id: id.clone(),
            name: member.name.clone(),
            this: *id == own,
            address: member.address,
            reached: None,
        };
        let mut computers: Vec<_> = state
            .roster
            .members
            .iter()
            .filter(|(_, member)| !member.removed)
            .map(|(id, member)| describe(id, member))
            .collect();
        computers.sort_by_key(|computer| (!computer.this, computer.name.clone()));
        computers
    }

    /// The paired computers, each with whether it answers now.
    pub async fn check(self: &Arc<Self>) -> Vec<Computer> {
        let results = self.sync_all().await;
        let mut computers = self.computers().await;
        for computer in &mut computers {
            computer.reached = results
                .iter()
                .find(|(id, _)| *id == computer.id)
                .map(|(_, reached)| *reached);
        }
        computers
    }

    /// The other paired computer with this name, or whose ID starts with this text: its ID and name.
    fn computer_in(&self, roster: &Roster, wanted: &str) -> Result<(String, String), Failure> {
        let own = self.id();
        let matches: Vec<_> = roster
            .others(&own)
            .filter(|(id, member)| {
                member.name == wanted || (wanted.len() >= 8 && id.starts_with(wanted))
            })
            .map(|(id, member)| (id.clone(), member.name.clone()))
            .collect();
        match matches.as_slice() {
            [] => Err(Failure::UnknownComputer),
            [one] => Ok(one.clone()),
            _ => Err(Failure::AmbiguousName),
        }
    }

    async fn other_computer(&self, wanted: &str) -> Result<(String, String), Failure> {
        self.computer_in(&self.state.lock().await.roster, wanted)
    }

    /// Remove a paired computer, named or by the start of its ID, and tell the others.
    pub async fn remove(self: &Arc<Self>, wanted: &str) -> Result<String, Failure> {
        let (name, ids) = {
            let mut state = self.state.lock().await;
            let own = self.id();
            let (id, name) = self.computer_in(&state.roster, wanted)?;
            // The removed computer is told too, so that it forgets the group.
            let ids: Vec<_> = state
                .roster
                .others(&own)
                .map(|(id, _)| id.clone())
                .collect();
            state.roster.remove(&id);
            self.save(&state.roster)?;
            (name, ids)
        };
        self.sync_each(ids).await;
        self.listen_as_needed().await?;
        Ok(name)
    }

    /// Leave the group and tell the others.
    pub async fn leave(self: &Arc<Self>) -> Result<(), Failure> {
        let (goodbye, others) = {
            let state = self.state.lock().await;
            let own = self.id();
            let others: Vec<_> = state
                .roster
                .others(&own)
                .map(|(id, member)| (id.clone(), member.address))
                .collect();
            let mut goodbye = state.roster.clone();
            goodbye.remove(&own);
            (goodbye, others)
        };
        // A computer that does not answer now learns it from one that did.
        let tasks: Vec<_> = others
            .into_iter()
            .map(|(id, address)| {
                let node = Arc::clone(self);
                let roster = goodbye.clone();
                tokio::spawn(async move { node.tell(&id, address, roster).await.is_ok() })
            })
            .collect();
        for task in tasks {
            let _ = task.await;
        }
        let mut state = self.state.lock().await;
        self.reset(&mut state)?;
        self.update_listener(&mut state).await?;
        Ok(())
    }

    /// Open "Add a computer". Returns the address the other computer types and the events of the pairing.
    ///
    /// The window closes after one computer has seen a number, whatever the answers are.
    pub async fn add(
        self: &Arc<Self>,
        name: Option<&str>,
    ) -> Result<(SocketAddrV4, mpsc::Receiver<PairingEvent>), Failure> {
        let ip = self.config.reach.own_address().ok_or(Failure::NoNetwork)?;
        let (events, receiver) = mpsc::channel(4);
        let mut state = self.state.lock().await;
        if state.joining
            || state
                .window
                .as_ref()
                .is_some_and(|window| !window.events.is_closed())
        {
            return Err(Failure::Busy);
        }
        self.rename_if_alone(&mut state, name)?;
        state.windows_opened += 1;
        let serial = state.windows_opened;
        state.window = Some(Window { serial, events });
        if let Err(error) = self.update_listener(&mut state).await {
            state.window = None;
            return Err(error.into());
        }
        let port = state
            .listener
            .as_ref()
            .map_or(self.config.port, |(port, _)| *port);
        let address = SocketAddrV4::new(ip, port);
        // The other computers learn from the group where to reach this one.
        if let Some(own) = state.roster.members.get_mut(&self.id()) {
            own.address = Some(address);
        }
        self.save(&state.roster)?;
        drop(state);

        let node = Arc::clone(self);
        let deadline = Instant::now() + PAIRING_WINDOW;
        tokio::spawn(async move {
            sleep_until(deadline).await;
            node.close_window(serial, Some(Failure::Expired)).await;
        });
        Ok((address, receiver))
    }

    async fn close_window(self: &Arc<Self>, serial: u64, failure: Option<Failure>) {
        let mut state = self.state.lock().await;
        if state
            .window
            .as_ref()
            .is_none_or(|window| window.serial != serial)
        {
            return;
        }
        let Some(window) = state.window.take() else {
            return;
        };
        let _ = self.update_listener(&mut state).await;
        drop(state);
        if let Some(failure) = failure {
            let _ = window.events.send(PairingEvent::Failed(failure)).await;
        }
    }

    /// Close an "Add a computer" whose events nobody reads any more, for a user who stops waiting.
    ///
    /// A window that another command opened since then stays open.
    pub async fn close_abandoned_window(self: &Arc<Self>) {
        let mut state = self.state.lock().await;
        if state
            .window
            .as_ref()
            .is_some_and(|window| window.events.is_closed())
        {
            state.window = None;
            let _ = self.update_listener(&mut state).await;
        }
    }

    async fn host_pairing<S: AsyncRead + AsyncWrite + Unpin>(
        self: Arc<Self>,
        mut stream: S,
        certificate: CertificateDer<'static>,
        ip: Ipv4Addr,
        their_commitment: String,
    ) -> Result<(), Failure> {
        let (open, own_name) = {
            let state = self.state.lock().await;
            (state.window.is_some(), self.name_in(&state.roster))
        };
        if !open {
            send(&mut stream, &Message::Refused { removed: false }).await?;
            let _ = receive(&mut stream).await;
            return Err(Failure::NotAdding);
        }
        let nonce = new_nonce()?;
        let challenge = commitment(Side::Host, &nonce, &own_name);
        send(
            &mut stream,
            &Message::PairChallenge {
                commitment: challenge,
            },
        )
        .await?;
        let Message::PairReveal {
            nonce: their_nonce,
            name,
            port,
        } = receive(&mut stream).await?
        else {
            return Err(unexpected());
        };
        let their_nonce = from_hex(&their_nonce).ok_or_else(unexpected)?;
        if commitment(Side::Joiner, &their_nonce, &name) != their_commitment
            || checked_name(&name).is_none()
        {
            return Err(unexpected());
        }
        // One computer sees a number for each "Add a computer", so nobody can try numbers until one matches.
        let (window, listen_port) = {
            let mut state = self.state.lock().await;
            let listen_port = state
                .listener
                .as_ref()
                .map_or(self.config.port, |(port, _)| *port);
            (state.window.take(), listen_port)
        };
        let Some(window) = window else {
            return Err(Failure::NotAdding);
        };
        let outcome = async {
            let number = comparison_number(
                &Party {
                    certificate: self.identity.certificate(),
                    nonce: &nonce,
                    name: &own_name,
                },
                &Party {
                    certificate: &certificate,
                    nonce: &their_nonce,
                    name: &name,
                },
            );
            let reveal = Message::PairReveal {
                nonce: to_hex(&nonce),
                name: own_name.clone(),
                port: listen_port,
            };
            send(&mut stream, &reveal).await?;
            let (answer, answered) = oneshot::channel();
            window
                .events
                .send(PairingEvent::Number {
                    number,
                    name: name.clone(),
                    answer,
                })
                .await
                .map_err(|_| Failure::RefusedHere)?;
            agree(&mut stream, answered).await?;
            let roster = {
                let mut state = self.state.lock().await;
                let address = Some(SocketAddrV4::new(ip, port));
                state
                    .roster
                    .admit(&self.identity, &certificate, &name, address)?;
                self.save(&state.roster)?;
                state.roster.clone()
            };
            send(&mut stream, &Message::PairWelcome { roster }).await?;
            let _ = receive(&mut stream).await;
            // The others learn of the new computer now, so they accept it when this one is off.
            let new_id = fingerprint(&certificate);
            let mut others = self.other_ids().await;
            others.retain(|id| *id != new_id);
            self.sync_each(others).await;
            Ok::<_, Failure>(())
        }
        .await;
        let _ = self.listen_as_needed().await;
        let event = match outcome {
            Ok(()) => PairingEvent::Joined { name },
            Err(failure) => PairingEvent::Failed(failure),
        };
        let _ = window.events.send(event).await;
        Ok(())
    }

    /// Join the computer at `address`, which has "Add a computer" open.
    pub async fn join(
        self: &Arc<Self>,
        address: SocketAddrV4,
        name: Option<&str>,
    ) -> Result<mpsc::Receiver<PairingEvent>, Failure> {
        if !self.config.reach.allows(*address.ip()) {
            return Err(Failure::BadAddress);
        }
        {
            let mut state = self.state.lock().await;
            if state.roster.others(&self.id()).next().is_some() {
                return Err(Failure::AlreadyPaired);
            }
            if state.joining || state.window.is_some() {
                return Err(Failure::Busy);
            }
            self.rename_if_alone(&mut state, name)?;
            state.joining = true;
            if let Err(error) = self.update_listener(&mut state).await {
                state.joining = false;
                return Err(error.into());
            }
        }
        let (events, receiver) = mpsc::channel(4);
        let node = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = node.join_pairing(address, &events).await;
            {
                let mut state = node.state.lock().await;
                state.joining = false;
                let _ = node.update_listener(&mut state).await;
            }
            let event = match outcome {
                Ok(name) => PairingEvent::Joined { name },
                Err(failure) => PairingEvent::Failed(failure),
            };
            let _ = events.send(event).await;
        });
        Ok(receiver)
    }

    async fn join_pairing(
        self: &Arc<Self>,
        address: SocketAddrV4,
        events: &mpsc::Sender<PairingEvent>,
    ) -> Result<String, Failure> {
        let stream = within(CONNECT_TIMEOUT, TcpStream::connect(address)).await?;
        // The joiner's own address, as the other computers can reach it.
        let own_ip = match stream.local_addr()? {
            std::net::SocketAddr::V4(local) => *local.ip(),
            std::net::SocketAddr::V6(_) => return Err(Failure::BadAddress),
        };
        let (mut stream, certificate) = within(CONNECT_TIMEOUT, self.tls.connect(stream)).await?;
        let own_name = self.name_in(&self.state.lock().await.roster);
        let nonce = new_nonce()?;
        let mine = commitment(Side::Joiner, &nonce, &own_name);
        send(&mut stream, &Message::PairCommit { commitment: mine }).await?;
        let their_commitment = match receive(&mut stream).await? {
            Message::PairChallenge { commitment } => commitment,
            Message::Refused { .. } => return Err(Failure::NotAdding),
            _ => return Err(unexpected()),
        };
        let reveal = Message::PairReveal {
            nonce: to_hex(&nonce),
            name: own_name.clone(),
            port: self.port_to_announce().await,
        };
        send(&mut stream, &reveal).await?;
        let Message::PairReveal {
            nonce: their_nonce,
            name,
            port,
        } = receive(&mut stream).await?
        else {
            return Err(Failure::NotAdding);
        };
        let their_nonce = from_hex(&their_nonce).ok_or_else(unexpected)?;
        if commitment(Side::Host, &their_nonce, &name) != their_commitment
            || checked_name(&name).is_none()
        {
            return Err(unexpected());
        }
        let number = comparison_number(
            &Party {
                certificate: &certificate,
                nonce: &their_nonce,
                name: &name,
            },
            &Party {
                certificate: self.identity.certificate(),
                nonce: &nonce,
                name: &own_name,
            },
        );
        let (answer, answered) = oneshot::channel();
        events
            .send(PairingEvent::Number {
                number,
                name: name.clone(),
                answer,
            })
            .await
            .map_err(|_| Failure::RefusedHere)?;
        agree(&mut stream, answered).await?;
        let Message::PairWelcome { mut roster } = receive(&mut stream).await? else {
            return Err(unexpected());
        };
        let host = fingerprint(&certificate);
        let own = self.id();
        if roster.active(&host).is_none() || roster.active(&own).is_none() {
            return Err(unexpected());
        }
        // Keep only entries whose key matches their ID and whose name can be shown.
        let mut checked = Roster::default();
        checked.merge(&roster);
        roster = checked;
        if let Some(member) = roster.members.get_mut(&host) {
            member.address = Some(SocketAddrV4::new(*address.ip(), port));
        }
        let mut state = self.state.lock().await;
        state.roster = roster;
        self.update_listener(&mut state).await?;
        let own_port = state
            .listener
            .as_ref()
            .map_or(self.config.port, |(port, _)| *port);
        if let Some(member) = state.roster.members.get_mut(&own) {
            member.address = Some(SocketAddrV4::new(own_ip, own_port));
        }
        self.save(&state.roster)?;
        Ok(name)
    }

    /// Run until the caller drops the future: listen when paired and keep the group up to date.
    pub async fn serve(self: &Arc<Self>) -> io::Result<()> {
        self.listen_as_needed().await?;
        self.start_forwards().await;
        loop {
            self.sync_all().await;
            self.listen_as_needed().await?;
            sleep(SYNC_INTERVAL).await;
        }
    }
}
