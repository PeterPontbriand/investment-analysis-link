//! Sharing services, opening the services of other computers and passing their connections.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;

use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::client::TlsStream;

use super::{CONNECT_TIMEOUT, Failure, Node, State, receive, send, unexpected, within};
use crate::identity::fingerprint;
use crate::relay::relay;
use crate::services::{MAX_SERVICES, Opened, Services, is_service_name};
use crate::wire::Message;

/// The most app connections that one computer passes at a time.
pub const MAX_STREAMS: usize = 64;

/// The local address of another computer's service, and what an app sends to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    /// The address on this computer that an app connects to.
    pub address: SocketAddrV4,
    /// The address that the service has on its own computer. An app sends it as the `Host` header.
    pub host: SocketAddrV4,
    /// Whether the other computer answered now.
    pub reached: bool,
}

/// Where local addresses start. The range is below the ports that systems give to outgoing connections, so a port
/// stays free for the service it was given to.
pub const FIRST_LOCAL_PORT: u16 = 29_340;
const LOCAL_PORTS: u16 = 400;

/// Listen on the port that the service had before, or on a new one of the range.
async fn listen(wanted: u16, first: u16, taken: &[u16]) -> Result<TcpListener, Failure> {
    if wanted != 0 {
        return TcpListener::bind(loopback(wanted))
            .await
            .map_err(|_| Failure::PortTaken);
    }
    for port in first..first.saturating_add(LOCAL_PORTS) {
        if !taken.contains(&port)
            && let Ok(listener) = TcpListener::bind(loopback(port)).await
        {
            return Ok(listener);
        }
    }
    Err(Failure::PortTaken)
}

fn loopback(port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
}

impl Node {
    fn store(&self, services: &Services) -> Result<(), Failure> {
        services.save(&self.config.folder)?;
        self.changed.send_replace(());
        Ok(())
    }

    /// Share a service of this computer with the paired computers.
    pub async fn share(self: &Arc<Self>, service: &str, port: u16) -> Result<(), Failure> {
        if !is_service_name(service) || port == 0 {
            return Err(Failure::BadName);
        }
        let mut state = self.state.lock().await;
        if !state.services.shared.contains_key(service)
            && state.services.shared.len() >= MAX_SERVICES
        {
            return Err(Failure::TooMany);
        }
        state.services.shared.insert(service.to_string(), port);
        self.store(&state.services)
    }

    /// Stop sharing a service. Its open connections close.
    pub async fn unshare(self: &Arc<Self>, service: &str) -> Result<(), Failure> {
        let mut state = self.state.lock().await;
        if state.services.shared.remove(service).is_none() {
            return Err(Failure::NotShared);
        }
        self.store(&state.services)
    }

    /// The shared and opened services.
    pub async fn services(&self) -> Services {
        self.state.lock().await.services.clone()
    }

    /// Give a service of another computer a local address. The address stays the same until [`Node::close`].
    pub async fn open_service(
        self: &Arc<Self>,
        service: &str,
        computer: &str,
    ) -> Result<Route, Failure> {
        if !is_service_name(service) {
            return Err(Failure::BadName);
        }
        let id = self.other_computer(computer).await?.0;
        // Ask the other computer outside the lock, so that a slow computer blocks nothing else.
        let found = self.find_remote(&id, service).await;

        let mut state = self.state.lock().await;
        if state.roster.active(&id).is_none() {
            return Err(Failure::UnknownComputer);
        }
        let known = state.services.find(&id, service).cloned();
        let (remote_port, reached) = match (found, &known) {
            (Ok(Some(port)), _) => (port, true),
            (Ok(None), _) => return Err(Failure::NotShared),
            (Err(_), Some(opened)) => (opened.remote_port, false),
            (Err(_), None) => return Err(Failure::Unreachable),
        };
        if known.is_none() && state.services.opened.len() >= MAX_SERVICES {
            return Err(Failure::TooMany);
        }
        let wanted = known.as_ref().map_or(0, |opened| opened.local_port);
        let local_port = self.start_forward(&mut state, &id, service, wanted).await?;
        state
            .services
            .opened
            .retain(|opened| opened.computer != id || opened.service != service);
        state.services.opened.push(Opened {
            computer: id,
            service: service.to_string(),
            local_port,
            remote_port,
        });
        self.store(&state.services)?;
        Ok(Route {
            address: loopback(local_port),
            host: loopback(remote_port),
            reached,
        })
    }

    /// Take back the local address of another computer's service.
    pub async fn close(self: &Arc<Self>, service: &str, computer: &str) -> Result<(), Failure> {
        let id = self.other_computer(computer).await?.0;
        let mut state = self.state.lock().await;
        if state.services.find(&id, service).is_none() {
            return Err(Failure::NotOpen);
        }
        state
            .services
            .opened
            .retain(|opened| opened.computer != id || opened.service != service);
        stop_forward(&mut state, &(id, service.to_string())).await;
        self.store(&state.services)
    }

    /// Listen on the local address of every opened service. A port that another program took stays closed.
    pub async fn start_forwards(self: &Arc<Self>) {
        let mut state = self.state.lock().await;
        for opened in state.services.opened.clone() {
            let _ = self
                .start_forward(
                    &mut state,
                    &opened.computer,
                    &opened.service,
                    opened.local_port,
                )
                .await;
        }
    }

    async fn start_forward(
        self: &Arc<Self>,
        state: &mut State,
        computer: &str,
        service: &str,
        wanted: u16,
    ) -> Result<u16, Failure> {
        let key = (computer.to_string(), service.to_string());
        if let Some((port, _)) = state.forwards.get(&key) {
            return Ok(*port);
        }
        let taken: Vec<_> = state
            .services
            .opened
            .iter()
            .map(|opened| opened.local_port)
            .collect();
        let listener = listen(wanted, self.config.first_local_port, &taken).await?;
        let port = listener.local_addr()?.port();
        let node = Arc::clone(self);
        let (computer, service) = key.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((app, _)) = listener.accept().await else {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                };
                let Ok(permit) = Arc::clone(&node.streams).try_acquire_owned() else {
                    continue;
                };
                let node = Arc::clone(&node);
                let (computer, service) = (computer.clone(), service.clone());
                tokio::spawn(async move {
                    // An app sees a failure as a closed connection.
                    let _ = node.forward(app, &computer, &service).await;
                    drop(permit);
                });
            }
        });
        state.forwards.insert(key, (port, task));
        Ok(port)
    }

    /// Drop what belongs to computers that are no longer paired.
    pub(super) async fn prune_forwards(&self, state: &mut State) -> std::io::Result<()> {
        let own = self.id();
        let gone = |state: &State, id: &str| id == own || state.roster.active(id).is_none();
        let keys: Vec<_> = state
            .forwards
            .keys()
            .filter(|(id, _)| gone(state, id))
            .cloned()
            .collect();
        for key in keys {
            stop_forward(state, &key).await;
        }
        let before = state.services.opened.len();
        let roster = &state.roster;
        state
            .services
            .opened
            .retain(|opened| roster.active(&opened.computer).is_some());
        if state.services.opened.len() != before {
            state.services.save(&self.config.folder)?;
        }
        Ok(())
    }

    /// Connect to a paired computer and check that it is that computer.
    async fn dial(&self, id: &str) -> Result<TlsStream<TcpStream>, Failure> {
        let address = {
            let state = self.state.lock().await;
            state.roster.active(id).and_then(|member| member.address)
        };
        let address = address
            .filter(|address| self.config.reach.allows(*address.ip()))
            .ok_or(Failure::Unreachable)?;
        let stream = within(CONNECT_TIMEOUT, TcpStream::connect(address)).await?;
        let (stream, certificate) = within(CONNECT_TIMEOUT, self.tls.connect(stream)).await?;
        if fingerprint(&certificate) != id {
            return Err(Failure::Unreachable);
        }
        Ok(stream)
    }

    /// Send a request about a service. Returns the connection and the service's port there.
    ///
    /// A computer that does not know us yet gets our group first.
    async fn ask(
        self: &Arc<Self>,
        id: &str,
        request: &Message,
    ) -> Result<(TlsStream<TcpStream>, Option<u16>), Failure> {
        for attempt in 0..2 {
            let mut stream = self.dial(id).await?;
            send(&mut stream, request).await?;
            match receive(&mut stream).await? {
                Message::Service { port } => return Ok((stream, port)),
                Message::Refused { .. } if attempt == 0 => self.sync_with(id).await?,
                Message::Refused { .. } => return Err(Failure::Unreachable),
                _ => return Err(unexpected()),
            }
        }
        Err(Failure::Unreachable)
    }

    async fn find_remote(
        self: &Arc<Self>,
        id: &str,
        service: &str,
    ) -> Result<Option<u16>, Failure> {
        let request = Message::Find {
            service: service.to_string(),
        };
        Ok(self.ask(id, &request).await?.1)
    }

    /// Pass one connection of an app on this computer to the other computer.
    async fn forward(
        self: Arc<Self>,
        app: TcpStream,
        computer: &str,
        service: &str,
    ) -> Result<(), Failure> {
        let mut changed = self.changed.subscribe();
        let request = Message::Connect {
            service: service.to_string(),
        };
        let (stream, port) = self.ask(computer, &request).await?;
        if port.is_none() {
            return Err(Failure::NotShared);
        }
        let passing = relay(app, stream, self.config.idle);
        tokio::pin!(passing);
        loop {
            {
                let state = self.state.lock().await;
                if state.roster.active(computer).is_none()
                    || state.services.find(computer, service).is_none()
                {
                    return Ok(());
                }
            }
            tokio::select! {
                () = &mut passing => return Ok(()),
                _ = changed.changed() => {}
            }
        }
    }

    /// Answer a paired computer that asks for a shared service.
    pub(super) async fn answer_service<S>(
        self: Arc<Self>,
        mut stream: S,
        peer: &str,
        service: &str,
        connect: bool,
    ) -> Result<(), Failure>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let mut changed = self.changed.subscribe();
        let (member, removed, port) = {
            let state = self.state.lock().await;
            (
                state.roster.active(peer).is_some(),
                state
                    .roster
                    .members
                    .get(peer)
                    .is_some_and(|member| member.removed),
                state.services.shared.get(service).copied(),
            )
        };
        if !member {
            send(&mut stream, &Message::Refused { removed }).await?;
            let _ = receive(&mut stream).await;
            return Ok(());
        }
        if !connect {
            send(&mut stream, &Message::Service { port }).await?;
            let _ = receive(&mut stream).await;
            return Ok(());
        }
        let permit = Arc::clone(&self.streams).try_acquire_owned();
        // The link connects to this computer only.
        let app = match port {
            Some(port) if permit.is_ok() => within(
                CONNECT_TIMEOUT,
                TcpStream::connect(SocketAddr::from(loopback(port))),
            )
            .await
            .ok(),
            _ => None,
        };
        let Some(app) = app else {
            send(&mut stream, &Message::Service { port: None }).await?;
            let _ = receive(&mut stream).await;
            return Ok(());
        };
        send(&mut stream, &Message::Service { port }).await?;
        let passing = relay(stream, app, self.config.idle);
        tokio::pin!(passing);
        loop {
            {
                let state = self.state.lock().await;
                if state.roster.active(peer).is_none()
                    || state.services.shared.get(service).copied() != port
                {
                    return Ok(());
                }
            }
            tokio::select! {
                () = &mut passing => return Ok(()),
                _ = changed.changed() => {}
            }
        }
    }
}

async fn stop_forward(state: &mut State, key: &(String, String)) {
    if let Some((_, task)) = state.forwards.remove(key) {
        task.abort();
        let _ = task.await;
    }
}
