//! The addresses the link uses: private IPv4 addresses of the local network only.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

/// The port the link listens on for other computers.
pub const DEFAULT_PORT: u16 = 49330;

/// Which addresses the link accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// Private and link-local addresses only.
    #[default]
    LocalNetwork,
    /// This computer only. The tests use it.
    Loopback,
}

impl Reach {
    /// Whether the link may talk to this address.
    pub fn allows(self, address: Ipv4Addr) -> bool {
        match self {
            Self::LocalNetwork => address.is_private() || address.is_link_local(),
            Self::Loopback => address.is_loopback(),
        }
    }

    /// The address to listen on.
    pub fn listen_address(self) -> Ipv4Addr {
        match self {
            Self::LocalNetwork => Ipv4Addr::UNSPECIFIED,
            Self::Loopback => Ipv4Addr::LOCALHOST,
        }
    }

    /// The private IPv4 address of `address`, when the link may talk to it.
    pub fn accept(self, address: SocketAddr) -> Option<SocketAddrV4> {
        match address {
            SocketAddr::V4(address) if self.allows(*address.ip()) => Some(address),
            _ => None,
        }
    }

    /// The address that another computer types to reach this one, when there is one.
    pub fn own_address(self) -> Option<Ipv4Addr> {
        if self == Self::Loopback {
            return Some(Ipv4Addr::LOCALHOST);
        }
        // Connecting a UDP socket sends nothing. It only makes the system choose the outgoing address.
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
        match socket.local_addr().ok()? {
            SocketAddr::V4(address) if self.allows(*address.ip()) => Some(*address.ip()),
            _ => None,
        }
    }
}
