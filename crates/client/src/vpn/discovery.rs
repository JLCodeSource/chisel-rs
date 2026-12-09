//! The discovery relay of an offered LAN (decision 0013 §16): it listens for mDNS and SSDP on
//! the offering client's LAN, passes what the offer's allowlist and address checks let
//! through as [`Frame`]s, and sends the VPN's queries onto the LAN from ports of its own.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::Instant;

use chisel_core::discovery::{Bucket, Dropped, Gate, Kind, Services};
use chisel_core::log::Logger;
use chisel_core::offers::Offer;
use chisel_core::prefix::Prefix;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// One datagram that crossed the filters, on its way to the VPN clients that may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frame {
    pub kind: Kind,
    /// The LAN host that sent it.
    pub src: SocketAddr,
    pub payload: Vec<u8>,
}

/// The relay of one offer.
pub(crate) struct Relay {
    _net: Prefix,
    _services: Services,
    _kinds: Vec<Kind>,
    _gates: HashMap<Kind, Gate>,
    _queries: HashMap<Kind, Bucket>,
    _log: Logger,
    _relayed: HashSet<String>,
}

impl Relay {
    /// The relay for `offer`, whose own sockets are `own`; `None` when it asks for no
    /// discovery.
    pub(crate) fn new(
        _offer: &Offer,
        _own: Vec<SocketAddr>,
        _log: Logger,
        _now: Instant,
    ) -> Option<Relay> {
        todo!()
    }

    /// A datagram from the LAN: the frame to relay, or why not.
    pub(crate) fn from_lan(
        &mut self,
        _kind: Kind,
        _src: SocketAddr,
        _payload: &[u8],
        _now: Instant,
    ) -> Result<Frame, Dropped> {
        todo!()
    }

    /// A query from a VPN client: the bytes to send onto the LAN, or why not.
    pub(crate) fn from_vpn(
        &mut self,
        _kind: Kind,
        _payload: &[u8],
        _now: Instant,
    ) -> Result<Vec<u8>, Dropped> {
        todo!()
    }

    /// How many datagrams were dropped for `why`.
    pub(crate) fn dropped(&self, _why: Dropped) -> u64 {
        todo!()
    }
}

/// The sockets of a relay: where it listens, and the ephemeral ports it queries from.
pub(crate) struct Lan {
    pub mdns: UdpSocket,
    pub ssdp: UdpSocket,
    pub mdns_send: UdpSocket,
    pub ssdp_send: UdpSocket,
    pub mdns_group: SocketAddr,
    pub ssdp_group: SocketAddr,
}

impl Lan {
    /// The relay's own sockets, to keep out of what it listens to.
    pub(crate) fn own(&self) -> io::Result<Vec<SocketAddr>> {
        todo!()
    }

    /// Sockets for a relay on the interface `iface`, listening on `ports` (mDNS, SSDP); with
    /// `join`, also in the multicast groups.
    pub(crate) fn bind(_iface: Ipv4Addr, _ports: (u16, u16), _join: bool) -> io::Result<Lan> {
        todo!()
    }
}

/// The address of the interface that holds `net`: the one the system routes to it from.
pub(crate) fn interface_for(_net: &Prefix) -> io::Result<Ipv4Addr> {
    todo!()
}

/// The running relays of the current connection's accepted offers.
#[derive(Debug, Default)]
pub(crate) struct Relays(Mutex<Vec<tokio::task::JoinHandle<()>>>);

impl Relays {
    /// Stops the relays running, and starts one for each of `offers` that asks for discovery.
    pub(crate) fn restart(&self, _offers: &[Offer], _log: &Logger) {
        todo!()
    }

    /// Stops every relay.
    pub(crate) fn stop(&self) {
        todo!()
    }

    /// How many relays run.
    pub(crate) fn running(&self) -> usize {
        todo!()
    }
}

/// Runs `relay` over `lan` until `queries` closes: LAN datagrams go out as frames, queries go
/// onto the LAN's groups.
pub(crate) async fn run(
    _relay: Relay,
    _lan: Lan,
    _out: mpsc::Sender<Frame>,
    _queries: mpsc::Receiver<(Kind, Vec<u8>)>,
) {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::log::{LogSink, Logger};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    type Lines = Arc<Mutex<Vec<String>>>;

    fn capture() -> (Logger, Lines) {
        let lines = Lines::default();
        let to = lines.clone();
        let sink = LogSink::new(move |r| to.lock().unwrap().push(r.line()));
        (Logger::new("client", true, Some(sink)), lines)
    }

    fn relay(offer: &str) -> (Relay, Lines) {
        let (log, lines) = capture();
        let offer: Offer = offer.parse().unwrap();
        (
            Relay::new(
                &offer,
                vec!["192.168.1.2:40000".parse().unwrap()],
                log,
                Instant::now(),
            )
            .expect("discovery asked for"),
            lines,
        )
    }

    fn name(n: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in n.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
        out.push(0);
        out
    }

    /// A DNS message: `questions`, and `(owner, type, rdata)` records.
    fn dns(response: bool, questions: &[&str], records: &[(&str, u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0, if response { 0x84 } else { 0 }, 0];
        out.extend((questions.len() as u16).to_be_bytes());
        out.extend((records.len() as u16).to_be_bytes());
        out.extend([0, 0, 0, 0]);
        for q in questions {
            out.extend(name(q));
            out.extend([0, 12, 0, 1]);
        }
        for (owner, typ, rdata) in records {
            out.extend(name(owner));
            out.extend(typ.to_be_bytes());
            out.extend([0x80, 1, 0, 0, 0, 120]);
            out.extend((rdata.len() as u16).to_be_bytes());
            out.extend(rdata);
        }
        out
    }

    fn printer(service: &str) -> Vec<u8> {
        dns(
            true,
            &[],
            &[(service, 12, name(&format!("Office.{service}")))],
        )
    }

    fn host(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 5353)
    }

    #[test]
    fn a_relay_exists_only_for_an_offer_that_asks_for_discovery() {
        let (log, _) = capture();
        let plain: Offer = "192.168.1.0/24".parse().unwrap();
        assert!(Relay::new(&plain, Vec::new(), log, Instant::now()).is_none());
    }

    #[test]
    fn an_allowed_answer_from_the_lan_is_framed_and_its_type_logged_once() {
        let (mut r, lines) = relay("192.168.1.0/24~mdns");
        let now = Instant::now();
        let pkt = printer("_ipp._tcp.local");
        let frame = r
            .from_lan(Kind::Mdns, host("192.168.1.9"), &pkt, now)
            .unwrap();
        assert_eq!(frame.payload, pkt);
        assert_eq!(frame.src, host("192.168.1.9"));
        let again = dns(
            true,
            &[],
            &[("_ipp._tcp.local", 12, name("Two._ipp._tcp.local"))],
        );
        r.from_lan(Kind::Mdns, host("192.168.1.9"), &again, now)
            .unwrap();
        let logged: Vec<String> = lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("discovery") && l.contains("_ipp._tcp.local"))
            .cloned()
            .collect();
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(logged[0].contains("192.168.1.9"), "{logged:?}");
    }

    #[test]
    fn a_forbidden_type_a_foreign_source_and_an_unoffered_kind_are_dropped_and_counted() {
        let (mut r, _) = relay("192.168.1.0/24~mdns");
        let now = Instant::now();
        let smb = printer("_smb._tcp.local");
        assert_eq!(
            r.from_lan(Kind::Mdns, host("192.168.1.9"), &smb, now),
            Err(Dropped::NotAllowed)
        );
        let ipp = printer("_ipp._tcp.local");
        assert_eq!(
            r.from_lan(Kind::Mdns, host("10.0.0.9"), &ipp, now),
            Err(Dropped::SourceOutsideOffer)
        );
        let upnp =
            b"NOTIFY * HTTP/1.1\r\nNT: upnp:rootdevice\r\nLOCATION: http://192.168.1.9/\r\n\r\n";
        assert_eq!(
            r.from_lan(Kind::Ssdp, host("192.168.1.9"), upnp, now),
            Err(Dropped::NotAllowed)
        );
        assert_eq!(r.dropped(Dropped::NotAllowed), 2);
        assert_eq!(r.dropped(Dropped::SourceOutsideOffer), 1);
    }

    #[test]
    fn the_offers_own_service_list_narrows_what_is_relayed() {
        let (mut r, _) = relay("192.168.1.0/24~mdns=_airplay._tcp");
        let now = Instant::now();
        assert_eq!(
            r.from_lan(
                Kind::Mdns,
                host("192.168.1.9"),
                &printer("_ipp._tcp.local"),
                now
            ),
            Err(Dropped::NotAllowed)
        );
        assert!(
            r.from_lan(
                Kind::Mdns,
                host("192.168.1.9"),
                &printer("_airplay._tcp.local"),
                now
            )
            .is_ok()
        );
    }

    #[test]
    fn a_vpn_query_for_an_allowed_type_goes_to_the_lan_and_an_answer_never_does() {
        let (mut r, _) = relay("192.168.1.0/24~mdns,ssdp");
        let now = Instant::now();
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        assert_eq!(r.from_vpn(Kind::Mdns, &q, now), Ok(q.clone()));
        // An answer from the VPN would announce a fake printer on the LAN.
        let fake = printer("_ipp._tcp.local");
        assert_eq!(
            r.from_vpn(Kind::Mdns, &fake, now),
            Err(Dropped::WrongDirection)
        );
        let search = b"M-SEARCH * HTTP/1.1\r\nST: upnp:rootdevice\r\n\r\n".to_vec();
        assert_eq!(r.from_vpn(Kind::Ssdp, &search, now), Ok(search.clone()));
        let smb = dns(false, &["_smb._tcp.local"], &[]);
        assert_eq!(r.from_vpn(Kind::Mdns, &smb, now), Err(Dropped::NotAllowed));
    }

    #[test]
    fn vpn_queries_are_rate_limited() {
        let (mut r, _) = relay("192.168.1.0/24~mdns");
        let now = Instant::now();
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        let sent = (0..100)
            .filter(|_| r.from_vpn(Kind::Mdns, &q, now).is_ok())
            .count();
        assert!((1..=40).contains(&sent), "{sent}");
        assert_eq!(r.from_vpn(Kind::Mdns, &q, now), Err(Dropped::RateLimited));
        assert!(
            r.from_vpn(Kind::Mdns, &q, now + Duration::from_secs(1))
                .is_ok()
        );
    }

    /// A relay over loopback sockets, with `peer` standing in for both multicast groups and
    /// the whole LAN (`127.0.0.0/8`).
    async fn looped() -> (
        UdpSocket,
        SocketAddr,
        SocketAddr,
        mpsc::Receiver<Frame>,
        mpsc::Sender<(Kind, Vec<u8>)>,
    ) {
        let bind = || async { UdpSocket::bind("127.0.0.1:0").await.unwrap() };
        let (peer, mdns, ssdp) = (bind().await, bind().await, bind().await);
        let (mdns_send, ssdp_send) = (bind().await, bind().await);
        let own = vec![
            mdns_send.local_addr().unwrap(),
            ssdp_send.local_addr().unwrap(),
        ];
        let (mdns_addr, send_addr) = (mdns.local_addr().unwrap(), mdns_send.local_addr().unwrap());
        let group = peer.local_addr().unwrap();
        let lan = Lan {
            mdns,
            ssdp,
            mdns_send,
            ssdp_send,
            mdns_group: group,
            ssdp_group: group,
        };
        let (log, _) = capture();
        let offer: Offer = "127.0.0.0/8~mdns,ssdp".parse().unwrap();
        let relay = Relay::new(&offer, own, log, Instant::now()).unwrap();
        let (out, frames) = mpsc::channel(8);
        let (queries, queries_rx) = mpsc::channel(8);
        tokio::spawn(run(relay, lan, out, queries_rx));
        (peer, mdns_addr, send_addr, frames, queries)
    }

    async fn within<T>(f: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), f)
            .await
            .expect("in time")
    }

    #[test]
    fn the_interface_of_an_offer_is_the_one_routed_to_it() {
        let net = |s: &str| s.parse::<Offer>().unwrap().net;
        assert_eq!(
            interface_for(&net("127.0.0.0/8")).unwrap(),
            Ipv4Addr::LOCALHOST
        );
        assert!(
            interface_for(&net("fd00::/64")).is_err(),
            "IPv4 only for now"
        );
    }

    #[tokio::test]
    async fn bound_sockets_sit_on_the_interface_with_senders_of_their_own() {
        let lan = Lan::bind(Ipv4Addr::LOCALHOST, (0, 0), false).unwrap();
        let (listen, send) = (
            lan.mdns.local_addr().unwrap(),
            lan.mdns_send.local_addr().unwrap(),
        );
        assert_eq!(listen.ip(), std::net::IpAddr::from(Ipv4Addr::LOCALHOST));
        assert_ne!(listen.port(), send.port());
        assert_eq!(lan.own().unwrap().len(), 2);
        assert_eq!(
            lan.mdns_group,
            "224.0.0.251:5353".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            lan.ssdp_group,
            "239.255.255.250:1900".parse::<SocketAddr>().unwrap()
        );
    }

    /// Another mDNS responder on the host (avahi) holds port 5353; the relay shares it.
    #[tokio::test]
    async fn the_listening_port_is_shared_with_other_responders() {
        let first = Lan::bind(Ipv4Addr::LOCALHOST, (0, 0), false).unwrap();
        let port = first.mdns.local_addr().unwrap().port();
        assert!(Lan::bind(Ipv4Addr::LOCALHOST, (port, 0), false).is_ok());
    }

    #[tokio::test]
    async fn offers_without_discovery_start_nothing_and_an_ipv6_one_says_why() {
        let (log, lines) = capture();
        let relays = Relays::default();
        relays.restart(&["192.168.1.0/24".parse().unwrap()], &log);
        assert_eq!(relays.running(), 0);
        relays.restart(&["fd00::/64~mdns".parse().unwrap()], &log);
        assert_eq!(relays.running(), 0);
        let logged = lines.lock().unwrap().join("\n");
        assert!(
            logged.contains("discovery") && logged.contains("fd00::/64"),
            "{logged}"
        );
    }

    #[tokio::test]
    async fn a_lan_answer_reaches_the_frame_stream_and_a_forbidden_one_does_not() {
        let (peer, mdns, _, mut frames, _queries) = looped().await;
        peer.send_to(&printer("_smb._tcp.local"), mdns)
            .await
            .unwrap();
        peer.send_to(&printer("_ipp._tcp.local"), mdns)
            .await
            .unwrap();
        let frame = within(frames.recv()).await.expect("a frame");
        assert_eq!(frame.kind, Kind::Mdns);
        assert_eq!(frame.payload, printer("_ipp._tcp.local"));
        assert!(frames.try_recv().is_err(), "the smb answer was not relayed");
    }

    #[tokio::test]
    async fn a_vpn_query_leaves_from_a_port_of_its_own_and_unicast_answers_return() {
        let (peer, mdns, _, mut frames, queries) = looped().await;
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        queries.send((Kind::Mdns, q.clone())).await.unwrap();
        let mut buf = [0u8; 2048];
        let (n, from) = within(peer.recv_from(&mut buf)).await.unwrap();
        assert_eq!(&buf[..n], &q[..]);
        assert_ne!(
            from, mdns,
            "never from the listening port, so answers come back unicast"
        );
        // The responder answers the sender, not the group.
        peer.send_to(&printer("_ipp._tcp.local"), from)
            .await
            .unwrap();
        let frame = within(frames.recv()).await.expect("a frame");
        assert_eq!(frame.payload, printer("_ipp._tcp.local"));
    }

    /// Multicast loopback hands the relay's own query back to its listener: that datagram comes
    /// from one of the relay's sockets and is not a LAN host's answer (0013 §16.5).
    #[test]
    fn a_datagram_from_the_relays_own_socket_is_never_relayed() {
        let (mut r, _) = relay("192.168.1.0/24~mdns");
        let own: SocketAddr = "192.168.1.2:40000".parse().unwrap();
        let ipp = printer("_ipp._tcp.local");
        assert_eq!(
            r.from_lan(Kind::Mdns, own, &ipp, Instant::now()),
            Err(Dropped::SourceOutsideOffer)
        );
    }
}
