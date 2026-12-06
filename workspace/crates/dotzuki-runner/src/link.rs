//! Declarative Link Play protocol & session wrapper for zero-Rust projects.
//!
//! Built on [`dotzuki_engine::link::NetworkTransport`] so native TCP/local
//! transports (`dotzuki-app::link`) and web transports (`dotzuki-web::link`
//! `BroadcastChannel` / WebSocket) share one fixed, serde-serializable wire
//! protocol for battles, item trades, and room handshakes.

use dotzuki_engine::link::{LinkRole, NetworkTransport, TransportError};
use serde::{Deserialize, Serialize};

/// Fixed, game-agnostic wire protocol for zero-Rust Link Play rooms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RunnerLinkMessage {
    /// Initial handshake announcing the room and active party roster.
    Hello {
        room: String,
        player_name: String,
        party_ids: Vec<String>,
    },
    /// Turn-by-turn link battle action selection.
    BattleAction {
        turn: u32,
        skill_id: String,
    },
    /// Offer an item (or party member) in a link trade room.
    TradeOffer {
        item_id: String,
        quantity: u32,
    },
    /// Accept the peer's current trade offer.
    TradeAccept,
    /// Short emote / chat line inside a link room.
    Chat {
        text: String,
    },
    /// Heartbeat ping/pong.
    Ping,
    Pong,
}

/// Active link session owned by a zero-Rust host or [`crate::RunnerGame`].
pub struct RunnerLinkSession {
    room: String,
    role: LinkRole,
    transport: Box<dyn NetworkTransport<RunnerLinkMessage>>,
    inbox: Vec<RunnerLinkMessage>,
}

impl RunnerLinkSession {
    /// Wrap any concrete [`NetworkTransport<RunnerLinkMessage>`] for `room`.
    pub fn new(
        room: impl Into<String>,
        role: LinkRole,
        transport: Box<dyn NetworkTransport<RunnerLinkMessage>>,
    ) -> Self {
        Self {
            room: room.into(),
            role,
            transport,
            inbox: Vec::new(),
        }
    }

    /// Create a connected in-memory host/guest pair for local play or tests.
    #[cfg(not(target_os = "none"))]
    pub fn local_pair(room: impl Into<String>) -> (Self, Self) {
        let room = room.into();
        let (host_t, guest_t) =
            dotzuki_engine::link::ChannelTransport::<RunnerLinkMessage>::new_pair();
        (
            Self::new(room.clone(), LinkRole::Host, Box::new(host_t)),
            Self::new(room, LinkRole::Guest, Box::new(guest_t)),
        )
    }

    /// Room identifier.
    pub fn room(&self) -> &str {
        &self.room
    }

    /// Local connection role (`Host` or `Guest`).
    pub fn role(&self) -> LinkRole {
        self.role
    }

    /// Send a protocol message to the connected peer.
    pub fn send(&mut self, msg: RunnerLinkMessage) -> Result<(), TransportError> {
        self.transport.send(msg)
    }

    /// Drain all currently buffered inbound messages without blocking.
    pub fn poll(&mut self) -> Result<Vec<RunnerLinkMessage>, TransportError> {
        while let Some(msg) = self.transport.try_recv()? {
            self.inbox.push(msg);
        }
        Ok(std::mem::take(&mut self.inbox))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_pair_exchanges_handshake_battle_and_trade_messages() {
        let (mut host, mut guest) = RunnerLinkSession::local_pair("arena-1");
        assert_eq!(host.room(), "arena-1");
        assert_eq!(host.role(), LinkRole::Host);
        assert_eq!(guest.role(), LinkRole::Guest);

        host.send(RunnerLinkMessage::Hello {
            room: "arena-1".to_string(),
            player_name: "Aria".to_string(),
            party_ids: vec!["aria".to_string()],
        })
        .unwrap();
        guest
            .send(RunnerLinkMessage::TradeOffer {
                item_id: "potion".to_string(),
                quantity: 2,
            })
            .unwrap();

        let from_host = guest.poll().unwrap();
        assert_eq!(from_host.len(), 1);
        assert!(matches!(from_host[0], RunnerLinkMessage::Hello { .. }));

        let from_guest = host.poll().unwrap();
        assert_eq!(
            from_guest,
            vec![RunnerLinkMessage::TradeOffer {
                item_id: "potion".to_string(),
                quantity: 2,
            }]
        );

        // Wire JSON codec round-trip check.
        let line = dotzuki_engine::link::codec::encode_line(&from_host[0]).unwrap();
        let decoded: RunnerLinkMessage = dotzuki_engine::link::codec::decode_line(&line).unwrap();
        assert_eq!(decoded, from_host[0]);
    }
}
