//! The server's hub for discovery frames (decision 0013 §16.8): the offering client's relay
//! sends the answers it let through, the consumers that opted in receive them, and their
//! queries go back to the owners. It re-checks every frame, so a client that lies about what it
//! relays gets nothing across, and it never routes an answer to an owner or a query to a
//! consumer: one hop, by construction.

use std::sync::{Arc, Mutex};

use chisel_core::offers::Offer;
use chisel_core::vpn::VpnPolicy;
use tokio::sync::mpsc;

/// A live view of a consumer's policy: the identities file as of now.
pub(crate) type PolicyView = Arc<dyn Fn() -> Option<VpnPolicy> + Send + Sync>;

/// What a frame did, for the log and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Delivered {
    /// How many peers it was sent to.
    pub to: usize,
    /// Why it went nowhere, when it did not.
    pub dropped: Option<chisel_core::discovery::Dropped>,
}

#[derive(Default)]
pub(crate) struct Hub {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    next: u64,
    owners: Vec<Peer<()>>,
    consumers: Vec<Peer<PolicyView>>,
}

struct Peer<T> {
    id: u64,
    identity: String,
    frames: mpsc::Sender<Vec<u8>>,
    extra: T,
}

/// A peer's place in the hub, released when dropped.
pub(crate) struct Attached {
    hub: Arc<Hub>,
    id: u64,
}

impl Drop for Attached {
    fn drop(&mut self) {
        let mut state = self.hub.state.lock().unwrap();
        state.owners.retain(|p| p.id != self.id);
        state.consumers.retain(|p| p.id != self.id);
    }
}

impl Hub {
    /// `identity` as the owner of offers: queries for it arrive on `queries`.
    pub(crate) fn attach_owner(
        self: &Arc<Hub>,
        _identity: &str,
        _queries: mpsc::Sender<Vec<u8>>,
    ) -> Attached {
        todo!()
    }

    /// `identity` as a consumer under `policy`: the answers it may see arrive on `frames`.
    pub(crate) fn attach_consumer(
        self: &Arc<Hub>,
        _identity: &str,
        _policy: PolicyView,
        _frames: mpsc::Sender<Vec<u8>>,
    ) -> Attached {
        todo!()
    }

    /// A frame body from the owner `identity`, whose accepted offers are `offers`: sent to every
    /// consumer whose policy lets it see the frame's hosts.
    pub(crate) fn from_owner(&self, _identity: &str, _offers: &[Offer], _body: &[u8]) -> Delivered {
        todo!()
    }

    /// A frame body from the consumer `identity`: a query, sent to the owners it discovers and
    /// whose offers allow it. `offers` gives an owner's accepted offers.
    pub(crate) fn from_consumer(
        &self,
        _identity: &str,
        _offers: &dyn Fn(&str) -> Vec<Offer>,
        _body: &[u8],
    ) -> Delivered {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::discovery::{Dropped, Kind, encode_frame, samples};

    fn ip(s: &str) -> std::net::IpAddr {
        s.parse().unwrap()
    }

    fn offer(text: &str) -> Offer {
        text.parse().unwrap()
    }

    /// A policy that reaches `lab` with discovery, minus the hosts in `deny`.
    fn viewing(opt_in: bool, deny: &[&str]) -> PolicyView {
        let policy: VpnPolicy = serde_json::from_value(serde_json::json!({
            "reach": [{"from": "lab", "to": "192.168.1.0/24", "discovery": opt_in}],
            "deny": deny.iter().map(|d| serde_json::json!({"to": d})).collect::<Vec<_>>(),
        }))
        .unwrap();
        Arc::new(move || Some(policy.clone()))
    }

    struct Wire {
        hub: Arc<Hub>,
        _held: Vec<Attached>,
        answers: Vec<(&'static str, mpsc::Receiver<Vec<u8>>)>,
        queries: mpsc::Receiver<Vec<u8>>,
    }

    /// The owner `lab` and the consumers `alice` (opted in), `bob` (not), and `carol` (opted in,
    /// with `192.168.1.66` denied).
    fn wire() -> Wire {
        let hub = Arc::new(Hub::default());
        let (q_tx, queries) = mpsc::channel(8);
        let mut held = vec![hub.attach_owner("lab", q_tx)];
        let mut answers = Vec::new();
        for (who, policy) in [
            ("alice", viewing(true, &[])),
            ("bob", viewing(false, &[])),
            ("carol", viewing(true, &["192.168.1.66/32"])),
        ] {
            let (tx, rx) = mpsc::channel(8);
            held.push(hub.attach_consumer(who, policy, tx));
            answers.push((who, rx));
        }
        Wire {
            hub,
            _held: held,
            answers,
            queries,
        }
    }

    fn lab_offers() -> Vec<Offer> {
        vec![offer("192.168.1.0/24~mdns,ssdp")]
    }

    fn answer(service: &str, host: &str) -> Vec<u8> {
        encode_frame(Kind::Mdns, &samples::mdns_answer(service, &[ip(host)]))
    }

    fn got(w: &mut Wire, who: &str) -> Option<Vec<u8>> {
        let (_, rx) = w.answers.iter_mut().find(|(n, _)| *n == who).unwrap();
        rx.try_recv().ok()
    }

    #[test]
    fn an_allowed_answer_reaches_the_consumers_that_opted_in_and_no_one_else() {
        let mut w = wire();
        let frame = answer("_ipp._tcp.local", "192.168.1.20");
        let sent = w.hub.from_owner("lab", &lab_offers(), &frame);
        assert_eq!(
            sent,
            Delivered {
                to: 2,
                dropped: None
            }
        );
        assert_eq!(got(&mut w, "alice"), Some(frame.clone()));
        assert_eq!(got(&mut w, "carol"), Some(frame));
        assert_eq!(got(&mut w, "bob"), None, "bob never opted in");
    }

    #[test]
    fn a_service_type_the_offer_does_not_allow_is_dropped() {
        let mut w = wire();
        let sent = w.hub.from_owner(
            "lab",
            &lab_offers(),
            &answer("_smb._tcp.local", "192.168.1.20"),
        );
        assert_eq!(
            sent,
            Delivered {
                to: 0,
                dropped: Some(Dropped::NotAllowed)
            }
        );
        assert_eq!(got(&mut w, "alice"), None);
    }

    #[test]
    fn an_address_outside_the_offer_is_dropped_whatever_the_owner_says() {
        let mut w = wire();
        let sent = w
            .hub
            .from_owner("lab", &lab_offers(), &answer("_ipp._tcp.local", "10.0.0.5"));
        assert_eq!(
            sent,
            Delivered {
                to: 0,
                dropped: Some(Dropped::OutsideOffer)
            }
        );
        assert_eq!(got(&mut w, "alice"), None);
    }

    #[test]
    fn a_denied_host_is_hidden_from_the_consumer_whose_deny_covers_it() {
        let mut w = wire();
        let frame = answer("_ipp._tcp.local", "192.168.1.66");
        let sent = w.hub.from_owner("lab", &lab_offers(), &frame);
        assert_eq!(sent.to, 1);
        assert_eq!(got(&mut w, "alice"), Some(frame));
        assert_eq!(got(&mut w, "carol"), None);
    }

    #[test]
    fn an_owner_without_discovery_or_a_frame_of_a_kind_it_did_not_ask_for_sends_nothing() {
        let mut w = wire();
        let frame = answer("_ipp._tcp.local", "192.168.1.20");
        let plain = [offer("192.168.1.0/24")];
        assert_eq!(w.hub.from_owner("lab", &plain, &frame).to, 0);
        let mdns_only = [offer("192.168.1.0/24~mdns")];
        let notify = encode_frame(
            Kind::Ssdp,
            &samples::ssdp_notify("upnp:rootdevice", "http://192.168.1.9/d.xml"),
        );
        assert_eq!(w.hub.from_owner("lab", &mdns_only, &notify).to, 0);
        assert_eq!(got(&mut w, "alice"), None);
    }

    #[test]
    fn an_owner_never_sends_to_itself_and_a_malformed_frame_goes_nowhere() {
        let hub = Arc::new(Hub::default());
        let (tx, mut rx) = mpsc::channel(8);
        let _own = hub.attach_consumer("lab", viewing(true, &[]), tx);
        let frame = answer("_ipp._tcp.local", "192.168.1.20");
        assert_eq!(hub.from_owner("lab", &lab_offers(), &frame).to, 0);
        assert!(rx.try_recv().is_err());
        assert_eq!(hub.from_owner("lab", &lab_offers(), &[9, 9]).to, 0);
    }

    fn offers_of(who: &str) -> Vec<Offer> {
        if who == "lab" {
            lab_offers()
        } else {
            Vec::new()
        }
    }

    #[test]
    fn a_query_reaches_the_owner_the_consumer_discovers_and_only_a_query_does() {
        let mut w = wire();
        let q = encode_frame(Kind::Mdns, &samples::mdns_query("_ipp._tcp.local"));
        assert_eq!(w.hub.from_consumer("alice", &offers_of, &q).to, 1);
        assert_eq!(w.queries.try_recv().ok(), Some(q.clone()));
        assert_eq!(
            w.hub.from_consumer("bob", &offers_of, &q).to,
            0,
            "not opted in"
        );
        let fake = answer("_ipp._tcp.local", "192.168.1.20");
        let sent = w.hub.from_consumer("alice", &offers_of, &fake);
        assert_eq!(
            sent,
            Delivered {
                to: 0,
                dropped: Some(Dropped::WrongDirection)
            }
        );
        let smb = encode_frame(Kind::Mdns, &samples::mdns_query("_smb._tcp.local"));
        assert_eq!(w.hub.from_consumer("alice", &offers_of, &smb).to, 0);
        assert!(w.queries.try_recv().is_err());
    }

    #[test]
    fn a_detached_peer_receives_nothing() {
        let mut w = wire();
        w._held.clear();
        let frame = answer("_ipp._tcp.local", "192.168.1.20");
        assert_eq!(w.hub.from_owner("lab", &lab_offers(), &frame).to, 0);
    }
}
