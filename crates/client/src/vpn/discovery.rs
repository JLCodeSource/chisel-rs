//! The discovery relay of an offered LAN (decision 0013 §16): it listens for mDNS and SSDP on
//! the offering client's LAN, passes what the offer's allowlist and address checks let
//! through as [`Frame`]s, and sends the VPN's queries onto the LAN from ports of its own.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chisel_core::discovery::{
    Bucket, Dropped, Gate, KIND_BURST, KIND_RATE, Kind, MAX_DATAGRAM, Services, addresses,
    decode_frame, encode_frame, mdns_answer, mdns_query, ssdp_answer, ssdp_query,
};
use chisel_core::log::Logger;
use chisel_core::offers::Offer;
use chisel_core::prefix::Prefix;
use chisel_core::vpn;
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use super::Session;
use crate::log::info;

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
    net: Prefix,
    services: Services,
    kinds: Vec<Kind>,
    gates: HashMap<Kind, Gate>,
    queries: HashMap<Kind, Bucket>,
    log: Logger,
    /// The service types already logged as relayed.
    relayed: HashSet<String>,
    drops: HashMap<Dropped, u64>,
}

impl Relay {
    /// The relay for `offer`, whose own sockets are `own`; `None` when it asks for no
    /// discovery.
    pub(crate) fn new(
        offer: &Offer,
        own: Vec<SocketAddr>,
        log: Logger,
        now: Instant,
    ) -> Option<Relay> {
        let asked = offer.discovery()?;
        let kinds = asked.kinds().to_vec();
        Some(Relay {
            net: offer.net,
            services: Services::new(asked.services()),
            gates: kinds
                .iter()
                .map(|k| (*k, Gate::new(offer.net, own.clone(), now)))
                .collect(),
            queries: kinds
                .iter()
                .map(|k| (*k, Bucket::new(KIND_RATE, KIND_BURST, now)))
                .collect(),
            kinds,
            log,
            relayed: HashSet::new(),
            drops: HashMap::new(),
        })
    }

    /// A datagram from the LAN: the frame to relay, or why not.
    pub(crate) fn on_lan(
        &mut self,
        kind: Kind,
        src: SocketAddr,
        payload: &[u8],
        now: Instant,
    ) -> Result<Frame, Dropped> {
        let checked = self.check_lan(kind, src, payload, now);
        let types = checked.inspect_err(|why| self.count(*why))?;
        for typ in types {
            if self.relayed.insert(typ.clone()) {
                info!(self.log, "VPN: discovery: relaying {typ} from {}", src.ip());
            }
        }
        Ok(Frame {
            kind,
            src,
            payload: payload.to_vec(),
        })
    }

    fn check_lan(
        &mut self,
        kind: Kind,
        src: SocketAddr,
        payload: &[u8],
        now: Instant,
    ) -> Result<Vec<String>, Dropped> {
        let gate = self.gates.get_mut(&kind).ok_or(Dropped::NotAllowed)?;
        gate.admit(src, payload, now)?;
        match kind {
            Kind::Mdns => mdns_answer(payload, &self.net, &self.services),
            Kind::Ssdp => ssdp_answer(payload, &self.net, &self.services).map(|t| vec![t]),
        }
    }

    /// A query from a VPN client: the bytes to send onto the LAN, or why not.
    pub(crate) fn on_vpn(
        &mut self,
        kind: Kind,
        payload: &[u8],
        now: Instant,
    ) -> Result<Vec<u8>, Dropped> {
        let checked = self.check_vpn(kind, payload, now);
        checked.inspect_err(|why| self.count(*why))?;
        Ok(payload.to_vec())
    }

    fn check_vpn(&mut self, kind: Kind, payload: &[u8], now: Instant) -> Result<(), Dropped> {
        if !self.kinds.contains(&kind) {
            return Err(Dropped::NotAllowed);
        }
        if payload.len() > MAX_DATAGRAM {
            return Err(Dropped::TooBig);
        }
        match kind {
            Kind::Mdns => mdns_query(payload, &self.services).map(drop)?,
            Kind::Ssdp => ssdp_query(payload, &self.services).map(drop)?,
        }
        let bucket = self.queries.get_mut(&kind).ok_or(Dropped::NotAllowed)?;
        bucket.take(now).then_some(()).ok_or(Dropped::RateLimited)
    }

    fn count(&mut self, why: Dropped) {
        *self.drops.entry(why).or_default() += 1;
    }

    /// How many datagrams were dropped for `why`.
    #[cfg(test)]
    pub(crate) fn dropped(&self, why: Dropped) -> u64 {
        self.drops.get(&why).copied().unwrap_or(0)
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

const MDNS_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const SSDP_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

impl Lan {
    /// The relay's own sockets, to keep out of what it listens to.
    pub(crate) fn own(&self) -> io::Result<Vec<SocketAddr>> {
        Ok(vec![
            self.mdns_send.local_addr()?,
            self.ssdp_send.local_addr()?,
        ])
    }

    /// Sockets for a relay on the interface `iface`, listening on `ports` (mDNS, SSDP); with
    /// `join`, also in the multicast groups. A joined listener binds the wildcard address,
    /// the only one Linux delivers multicast to; the source check keeps other interfaces out.
    /// Ports are shared (`SO_REUSEADDR` and `SO_REUSEPORT`) with a responder already there.
    pub(crate) fn bind(iface: Ipv4Addr, ports: (u16, u16), join: bool) -> io::Result<Lan> {
        let listen = |port: u16, group: Ipv4Addr| -> io::Result<UdpSocket> {
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            socket.set_reuse_address(true)?;
            #[cfg(unix)]
            socket.set_reuse_port(true)?;
            socket.set_nonblocking(true)?;
            let at = if join { Ipv4Addr::UNSPECIFIED } else { iface };
            socket.bind(&SocketAddr::new(at.into(), port).into())?;
            if join {
                socket.join_multicast_v4(&group, &iface)?;
            }
            UdpSocket::from_std(socket.into())
        };
        let send = |ttl: u32| -> io::Result<UdpSocket> {
            let socket = std::net::UdpSocket::bind((iface, 0))?;
            socket.set_nonblocking(true)?;
            let sock = SockRef::from(&socket);
            sock.set_multicast_if_v4(&iface)?;
            sock.set_multicast_ttl_v4(ttl)?;
            UdpSocket::from_std(socket)
        };
        Ok(Lan {
            mdns: listen(ports.0, MDNS_GROUP)?,
            ssdp: listen(ports.1, SSDP_GROUP)?,
            // RFC 6762 §11: mDNS is sent with TTL 255; SSDP's default is small.
            mdns_send: send(255)?,
            ssdp_send: send(2)?,
            mdns_group: SocketAddr::new(MDNS_GROUP.into(), 5353),
            ssdp_group: SocketAddr::new(SSDP_GROUP.into(), 1900),
        })
    }
}

/// The address of the interface that holds `net`: the one the system routes to it from.
pub(crate) fn interface_for(net: &Prefix) -> io::Result<Ipv4Addr> {
    let IpAddr::V4(dst) = net.addr() else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "discovery relays IPv4 networks only",
        ));
    };
    let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    probe.connect((dst, 9))?;
    match probe.local_addr()?.ip() {
        IpAddr::V4(iface) => Ok(iface),
        IpAddr::V6(_) => Err(io::Error::other("no IPv4 interface reaches the network")),
    }
}

/// The connection a relay or an emitter talks to the server over.
#[derive(Clone)]
pub(crate) struct Link {
    pub session: Arc<Session>,
    /// The extension domain the session agreed.
    pub domain: String,
}

/// Which end of the hub a set of sockets serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// An offering client's relay, on its LAN.
    Owner,
    /// A consumer's emitter, on its local interface.
    Consumer,
}

/// A test's own sockets in place of the LAN's.
#[cfg(test)]
pub(crate) type TestLan = std::sync::Arc<dyn Fn(Role) -> io::Result<Lan> + Send + Sync>;
#[cfg(test)]
pub(crate) static TEST_LAN: Mutex<Option<TestLan>> = Mutex::new(None);

/// The sockets for `role` on `iface`.
fn lan_for(role: Role, iface: Ipv4Addr) -> io::Result<Lan> {
    #[cfg(test)]
    if let Some(lan) = TEST_LAN.lock().unwrap().clone() {
        return lan(role);
    }
    let _ = role;
    Lan::bind(iface, (5353, 1900), true)
}

/// The running relays of the current connection's accepted offers.
#[derive(Debug, Default)]
pub(crate) struct Relays {
    relays: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The consumer's emitter, when it is one.
    emitter: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Relays {
    /// Stops the relays running, and starts one for each of `offers` that asks for discovery.
    pub(crate) fn restart(&self, offers: &[Offer], log: &Logger, link: Option<Link>) {
        self.stop_relays();
        for offer in offers.iter().filter(|o| o.discovery().is_some()) {
            match start(offer, log, link.clone()) {
                Ok(task) => self.relays.lock().unwrap().push(task),
                Err(e) => info!(log, "VPN: discovery for {} unavailable: {e}", offer.net),
            }
        }
    }

    /// Starts the consumer's emitter on `iface`, in place of one running (0013 §16.8).
    pub(crate) fn consume(&self, iface: Ipv4Addr, routes: Vec<Prefix>, link: Link, log: &Logger) {
        match emit(iface, routes, link, log.clone()) {
            Ok(task) => {
                if let Some(old) = self.emitter.lock().unwrap().replace(task) {
                    old.abort();
                }
            }
            Err(e) => info!(log, "VPN: discovery on {iface} unavailable: {e}"),
        }
    }

    fn stop_relays(&self) {
        for task in self.relays.lock().unwrap().drain(..) {
            task.abort();
        }
    }

    /// Stops every relay and the emitter.
    pub(crate) fn stop(&self) {
        self.stop_relays();
        if let Some(task) = self.emitter.lock().unwrap().take() {
            task.abort();
        }
    }

    /// How many relays run.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.relays.lock().unwrap().len()
    }
}

impl Drop for Relays {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the relay of `offer` on its LAN. With a `link` its frames go to the server's hub and
/// its queries come from it (0013 §16.8); without one this is a dry run that shows an operator
/// which types would cross.
fn start(
    offer: &Offer,
    log: &Logger,
    link: Option<Link>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let iface = interface_for(&offer.net)?;
    let lan = lan_for(Role::Owner, iface)?;
    let relay = Relay::new(offer, lan.own()?, log.clone(), Instant::now())
        .ok_or_else(|| io::Error::other("the offer asks for no discovery"))?;
    info!(log, "VPN: discovery relay for {} on {iface}", offer.net);
    let (out, mut frames) = mpsc::channel(64);
    let (queries, inbox) = mpsc::channel(64);
    let log = log.clone();
    Ok(tokio::spawn(async move {
        let hub = async {
            let Some(link) = link else {
                // Held, so the relay keeps running until it is aborted.
                let _queries = queries;
                while frames.recv().await.is_some() {}
                return;
            };
            let wire = |frame: Frame| encode_frame(frame.kind, &frame.payload);
            let toward = |body: Vec<u8>| {
                decode_frame(&body).is_some_and(|(kind, payload)| {
                    queries.try_send((kind, payload.to_vec())).is_ok()
                })
            };
            if let Err(e) = bridge(&link, vpn::DISC_OFFER, &mut frames, wire, toward).await {
                info!(log, "VPN: discovery channel: {e}");
            }
        };
        tokio::join!(run(relay, lan, out, inbox), hub);
    }))
}

/// Opens the discovery channel as `role`, writing what `frames` yields (as `wire` encodes it)
/// and handing each frame the server sends to `toward`, until the channel ends.
async fn bridge<T>(
    link: &Link,
    role: &[u8],
    frames: &mut mpsc::Receiver<T>,
    wire: impl Fn(T) -> Vec<u8>,
    toward: impl FnMut(Vec<u8>) -> bool,
) -> Result<(), String> {
    let channel = link
        .session
        .channel_open_custom(vpn::wire_name(vpn::DISC, &link.domain), role)
        .await
        .map_err(|e| e.to_string())?;
    let (out, mut outgoing) = mpsc::channel::<Vec<u8>>(64);
    let feed = async {
        while let Some(frame) = frames.recv().await {
            if out.send(wire(frame)).await.is_err() {
                return;
            }
        }
        // Held, so the channel stays open for the server to send.
        std::future::pending::<()>().await;
    };
    let pumped = chisel_tunnel::packets::pump(channel.into_stream(), 1500, &mut outgoing, toward);
    tokio::select! {
        _ = feed => {}
        _ = pumped => {}
    }
    Ok(())
}

/// A consumer's emitter (0013 §16.8): what the hub sends goes onto the network of `iface`
/// untouched, but only when every address it names is in a granted route, and no faster than
/// the relay's own rate; the queries local hosts send go to the hub. Neither follows a loop:
/// the emitter's own sockets are not listened to.
fn emit(
    iface: Ipv4Addr,
    routes: Vec<Prefix>,
    link: Link,
    log: Logger,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let lan = Arc::new(lan_for(Role::Consumer, iface)?);
    let own = lan.own()?;
    info!(log, "VPN: discovery consumer on {iface}");
    Ok(tokio::spawn(async move {
        let (queries, mut asked) = mpsc::channel::<(Kind, Vec<u8>)>(64);
        let now = Instant::now();
        let mut answers: HashMap<Kind, Bucket> = [Kind::Mdns, Kind::Ssdp]
            .map(|k| (k, Bucket::new(KIND_RATE, KIND_BURST, now)))
            .into();
        let sending = lan.clone();
        let toward = move |body: Vec<u8>| {
            let Some((kind, payload)) = decode_frame(&body) else {
                return false;
            };
            let inside = addresses(kind, payload)
                .iter()
                .all(|ip| routes.iter().any(|r| r.contains(*ip)));
            if payload.len() > MAX_DATAGRAM
                || !inside
                || !answers
                    .get_mut(&kind)
                    .is_some_and(|b| b.take(Instant::now()))
            {
                return false;
            }
            let (socket, group) = match kind {
                Kind::Mdns => (&sending.mdns_send, sending.mdns_group),
                Kind::Ssdp => (&sending.ssdp_send, sending.ssdp_group),
            };
            socket.try_send_to(payload, group).is_ok()
        };
        let listen = async {
            let services = Services::new(&[]);
            let mut limits: HashMap<Kind, Bucket> = [Kind::Mdns, Kind::Ssdp]
                .map(|k| (k, Bucket::new(KIND_RATE, KIND_BURST, Instant::now())))
                .into();
            let (mut a, mut b) = ([0u8; 2048], [0u8; 2048]);
            loop {
                let (kind, received, buf) = tokio::select! {
                    r = lan.mdns.recv_from(&mut a) => (Kind::Mdns, r, &a),
                    r = lan.ssdp.recv_from(&mut b) => (Kind::Ssdp, r, &b),
                };
                let Ok((n, src)) = received else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let payload = &buf[..n];
                let valid = match kind {
                    Kind::Mdns => mdns_query(payload, &services).is_ok(),
                    Kind::Ssdp => ssdp_query(payload, &services).is_ok(),
                };
                if !own.contains(&src)
                    && valid
                    && limits
                        .get_mut(&kind)
                        .is_some_and(|b| b.take(Instant::now()))
                {
                    let _ = queries.try_send((kind, payload.to_vec()));
                }
            }
        };
        let wire = |(kind, payload): (Kind, Vec<u8>)| encode_frame(kind, &payload);
        tokio::select! {
            _ = listen => {}
            r = bridge(&link, vpn::DISC_CONSUME, &mut asked, wire, toward) => {
                if let Err(e) = r {
                    info!(log, "VPN: discovery channel: {e}");
                }
            }
        }
    }))
}

/// Runs `relay` over `lan` until `queries` closes: LAN datagrams go out as frames (dropped
/// when nobody takes them fast enough), queries go onto the LAN's groups.
pub(crate) async fn run(
    mut relay: Relay,
    lan: Lan,
    out: mpsc::Sender<Frame>,
    mut queries: mpsc::Receiver<(Kind, Vec<u8>)>,
) {
    let (mut a, mut b, mut c, mut d) = ([0u8; 2048], [0u8; 2048], [0u8; 2048], [0u8; 2048]);
    loop {
        let (kind, received, buf) = tokio::select! {
            r = lan.mdns.recv_from(&mut a) => (Kind::Mdns, r, &a),
            r = lan.mdns_send.recv_from(&mut b) => (Kind::Mdns, r, &b),
            r = lan.ssdp.recv_from(&mut c) => (Kind::Ssdp, r, &c),
            r = lan.ssdp_send.recv_from(&mut d) => (Kind::Ssdp, r, &d),
            q = queries.recv() => {
                let Some((kind, payload)) = q else { return };
                if let Ok(bytes) = relay.on_vpn(kind, &payload, Instant::now()) {
                    let (socket, group) = match kind {
                        Kind::Mdns => (&lan.mdns_send, lan.mdns_group),
                        Kind::Ssdp => (&lan.ssdp_send, lan.ssdp_group),
                    };
                    let _ = socket.send_to(&bytes, group).await;
                }
                continue;
            }
        };
        match received {
            Ok((n, src)) => {
                if let Ok(frame) = relay.on_lan(kind, src, &buf[..n], Instant::now()) {
                    let _ = out.try_send(frame);
                }
            }
            // A socket that keeps failing must not spin the loop.
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

#[cfg(test)]
mod e2e;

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
            .on_lan(Kind::Mdns, host("192.168.1.9"), &pkt, now)
            .unwrap();
        assert_eq!(frame.payload, pkt);
        assert_eq!(frame.src, host("192.168.1.9"));
        let again = dns(
            true,
            &[],
            &[("_ipp._tcp.local", 12, name("Two._ipp._tcp.local"))],
        );
        r.on_lan(Kind::Mdns, host("192.168.1.9"), &again, now)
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
            r.on_lan(Kind::Mdns, host("192.168.1.9"), &smb, now),
            Err(Dropped::NotAllowed)
        );
        let ipp = printer("_ipp._tcp.local");
        assert_eq!(
            r.on_lan(Kind::Mdns, host("10.0.0.9"), &ipp, now),
            Err(Dropped::SourceOutsideOffer)
        );
        let upnp =
            b"NOTIFY * HTTP/1.1\r\nNT: upnp:rootdevice\r\nLOCATION: http://192.168.1.9/\r\n\r\n";
        assert_eq!(
            r.on_lan(Kind::Ssdp, host("192.168.1.9"), upnp, now),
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
            r.on_lan(
                Kind::Mdns,
                host("192.168.1.9"),
                &printer("_ipp._tcp.local"),
                now
            ),
            Err(Dropped::NotAllowed)
        );
        assert!(
            r.on_lan(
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
        assert_eq!(r.on_vpn(Kind::Mdns, &q, now), Ok(q.clone()));
        // An answer from the VPN would announce a fake printer on the LAN.
        let fake = printer("_ipp._tcp.local");
        assert_eq!(
            r.on_vpn(Kind::Mdns, &fake, now),
            Err(Dropped::WrongDirection)
        );
        let search = b"M-SEARCH * HTTP/1.1\r\nST: upnp:rootdevice\r\n\r\n".to_vec();
        assert_eq!(r.on_vpn(Kind::Ssdp, &search, now), Ok(search.clone()));
        let smb = dns(false, &["_smb._tcp.local"], &[]);
        assert_eq!(r.on_vpn(Kind::Mdns, &smb, now), Err(Dropped::NotAllowed));
    }

    #[test]
    fn vpn_queries_are_rate_limited() {
        let (mut r, _) = relay("192.168.1.0/24~mdns");
        let now = Instant::now();
        let q = dns(false, &["_ipp._tcp.local"], &[]);
        let sent = (0..100)
            .filter(|_| r.on_vpn(Kind::Mdns, &q, now).is_ok())
            .count();
        assert!((1..=40).contains(&sent), "{sent}");
        assert_eq!(r.on_vpn(Kind::Mdns, &q, now), Err(Dropped::RateLimited));
        assert!(
            r.on_vpn(Kind::Mdns, &q, now + Duration::from_secs(1))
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
        relays.restart(&["192.168.1.0/24".parse().unwrap()], &log, None);
        assert_eq!(relays.running(), 0);
        relays.restart(&["fd00::/64~mdns".parse().unwrap()], &log, None);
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
            r.on_lan(Kind::Mdns, own, &ipp, Instant::now()),
            Err(Dropped::SourceOutsideOffer)
        );
    }
}
