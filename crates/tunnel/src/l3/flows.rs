//! The flow table of the stateful inbound rule (decision 0019 §6.5): bounded, with an idle
//! timeout per protocol and LRU eviction at a cap.

use std::time::{Duration, Instant};

use super::header::Parsed;

/// The table's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most flows kept; at the cap the least recently used goes.
    pub max_flows: usize,
    /// Idle time after which a UDP or ICMP flow is forgotten (`CHISEL_UDP_DEADLINE`).
    pub udp_idle: Duration,
    /// Idle time after which a TCP flow is forgotten.
    pub tcp_idle: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_flows: 65_536,
            udp_idle: Duration::from_secs(15),
            tcp_idle: Duration::from_secs(900),
        }
    }
}

/// The flows a peer started.
#[derive(Debug)]
pub struct FlowTable {
    limits: Limits,
}

impl FlowTable {
    /// An empty table.
    pub fn new(limits: Limits) -> FlowTable {
        FlowTable { limits }
    }

    /// Records (or refreshes) the flow `packet`, from the peer, opens or continues.
    pub fn outbound(&mut self, packet: &Parsed, now: Instant) {
        let _ = (packet, now);
        todo!()
    }

    /// Whether `packet`, toward the peer, replies to a live flow (or is an ICMP error about one);
    /// a hit refreshes the flow.
    pub fn inbound(&mut self, packet: &Parsed, now: Instant) -> bool {
        let _ = (packet, now);
        todo!()
    }

    /// How many flows are kept (expired ones are forgotten when met, or on insertion).
    pub fn len(&self) -> usize {
        todo!()
    }

    /// Whether no flow is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
