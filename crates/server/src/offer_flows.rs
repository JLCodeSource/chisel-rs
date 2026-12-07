//! Flows into offered networks, opened by the server's own proxies (decision 0013 §5, §8): a
//! destination goes to the client that owns the offer holding it, over a `vpn-tcp@D` channel
//! the server opens towards that client. A destination nobody owns, or whose owner is away,
//! fails at once and never reaches the server's own egress.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use chisel_core::mappings::Proto;
use chisel_core::policy::Rule;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::vpn::Offers;

/// A channel to a client, whatever carries it.
pub trait OfferIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> OfferIo for T {}

/// The open end of a flow.
pub type OfferStream = Box<dyn OfferIo>;

/// What opening a flow yields.
pub type OpenFuture<'a> =
    Pin<Box<dyn Future<Output = Result<OfferStream, russh::Error>> + Send + 'a>>;

/// A session's way to open `vpn-tcp@D` / `vpn-udp@D` channels towards its client.
pub trait Opener: Send + Sync {
    fn open(&self, proto: Proto, dst: SocketAddr) -> OpenFuture<'_>;
}

/// What the server's flows into offered networks are limited by.
#[derive(Debug, Clone)]
pub struct FlowConfig {
    /// Concurrent TCP flows per offering identity (`--vpn-offer-max-flows`).
    pub max_flows: usize,
    /// The allow rules for `@local`, the server's proxies (0013 §5): none, no access.
    pub local: Vec<Rule>,
    /// The deny rules for `@local`.
    pub local_deny: Vec<Rule>,
}

impl Default for FlowConfig {
    fn default() -> Self {
        FlowConfig {
            max_flows: 1024,
            local: Vec::new(),
            local_deny: Vec::new(),
        }
    }
}

/// Why a flow into an offered network did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowError {
    /// In no offer, and in no prefix an identity may offer.
    NotOffered,
    /// In a prefix an identity may offer, which nobody owns now.
    Reserved,
    /// Its owner is away, within the hold time.
    Offline,
    /// `@local`'s policy refuses it.
    Denied(String),
    /// The owner is at its flow limit.
    Limit,
    /// The client refused it (0013 §4), with its text.
    Refused(String),
    /// The client could not reach it, with its text.
    Failed(String),
}

/// An open flow: the channel, and its place among its owner's flows while it lives.
pub struct Flow {
    pub stream: OfferStream,
    _slot: Slot,
}

struct Slot(Arc<AtomicUsize>);

impl Offers {
    /// The limits and `@local` rules of the proxies' flows.
    pub fn with_flows(self, config: FlowConfig) -> Offers {
        let _ = config;
        todo!()
    }

    /// Session `session` of `identity` serves new flows from now on, in place of the older
    /// ones (0013 §8: the newest serves, the others finish theirs); until the guard drops.
    pub fn attach(&self, identity: &str, session: u32, opener: Arc<dyn Opener>) -> Attachment {
        let _ = (identity, session, opener);
        todo!()
    }

    /// The prefixes some identity may offer, reserved while unowned (0013 §8).
    pub fn set_reserved(&self, reserved: Vec<chisel_core::prefix::Prefix>) {
        let _ = reserved;
        todo!()
    }

    /// Open a `proto` flow to `dst` for `@local`.
    pub async fn open(&self, dst: SocketAddr, proto: Proto) -> Result<Flow, FlowError> {
        let _ = (dst, proto);
        todo!()
    }
}

/// A session's place among the openers of its identity.
pub struct Attachment;

impl FlowError {
    /// The SOCKS5 reply code for it (0013 §5).
    pub fn socks_code(&self) -> u8 {
        todo!()
    }

    /// The HTTP status of it (0013 §5).
    pub fn http_status(&self) -> u16 {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chisel_core::offers::Limits;
    use chisel_core::vpn::VpnPolicy;
    use russh::ChannelOpenFailure;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// An opener whose far ends the test keeps, and which can be told to fail.
    #[derive(Default)]
    struct Fake {
        opened: Mutex<Vec<(Proto, SocketAddr)>>,
        far: Mutex<Vec<tokio::io::DuplexStream>>,
        fail: Mutex<Option<ChannelOpenFailure>>,
    }

    impl Opener for Fake {
        fn open(&self, proto: Proto, dst: SocketAddr) -> OpenFuture<'_> {
            Box::pin(async move {
                self.opened.lock().unwrap().push((proto, dst));
                if let Some(f) = self.fail.lock().unwrap().clone() {
                    return Err(russh::Error::ChannelOpenFailure(f));
                }
                let (near, far) = tokio::io::duplex(1024);
                self.far.lock().unwrap().push(far);
                Ok(Box::new(near) as OfferStream)
            })
        }
    }

    fn sock(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn rules(list: &[&str]) -> Vec<Rule> {
        list.iter().map(|r| r.parse().unwrap()).collect()
    }

    /// Offers where `lab` offers `10.8.0.0/16` through `fake`, and `@local` may reach `allow`.
    fn offering(allow: &[&str], max_flows: usize) -> (Offers, Arc<Fake>, Attachment) {
        let offers =
            Offers::new(Duration::from_secs(600), Limits::default()).with_flows(FlowConfig {
                max_flows,
                local: rules(allow),
                local_deny: Vec::new(),
            });
        offers.connect("lab");
        let policy: VpnPolicy = VpnPolicy {
            offer: rules(&["10.8.0.0/16"]),
            ..VpnPolicy::default()
        };
        let judged = offers
            .declare(
                "lab",
                Some(&policy),
                br#"{"Offers":[{"Net":"10.8.0.0/16"}]}"#,
            )
            .unwrap();
        assert_eq!(judged.accepted, ["10.8.0.0/16"]);
        let fake = Arc::new(Fake::default());
        let attached = offers.attach("lab", 1, fake.clone());
        (offers, fake, attached)
    }

    /// 0013 §5: a flow to an owned, allowed destination is a channel to its owner.
    #[tokio::test]
    async fn a_flow_into_an_offer_is_a_channel_to_its_owner() {
        let (offers, fake, _a) = offering(&["@local -> 10.8.0.0/16"], 4);
        let mut flow = offers.open(sock("10.8.1.5:22"), Proto::Tcp).await.unwrap();
        assert_eq!(
            *fake.opened.lock().unwrap(),
            [(Proto::Tcp, sock("10.8.1.5:22"))]
        );
        let mut far = fake.far.lock().unwrap().pop().unwrap();
        flow.stream.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        far.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
    }

    /// 0013 §5, §8: nothing outside the offers is reached, and a prefix an identity may offer
    /// is reserved: both fail at once, and neither asks a client.
    #[tokio::test]
    async fn a_destination_outside_the_offers_fails_without_asking_a_client() {
        let (offers, fake, _a) = offering(&["@local -> *"], 4);
        offers.set_reserved(vec!["192.168.0.0/16".parse().unwrap()]);
        let err = |r: Result<Flow, FlowError>| r.err().unwrap();
        assert_eq!(
            err(offers.open(sock("8.8.8.8:53"), Proto::Tcp).await),
            FlowError::NotOffered
        );
        assert_eq!(
            err(offers.open(sock("192.168.1.1:22"), Proto::Tcp).await),
            FlowError::Reserved
        );
        assert!(fake.opened.lock().unwrap().is_empty());
    }

    /// 0013 §8: an owner that is away fails its flows at once, within the hold time.
    #[tokio::test]
    async fn an_offline_owner_fails_at_once() {
        let (offers, fake, attached) = offering(&["@local -> 10.8.0.0/16"], 4);
        drop(attached);
        offers.disconnect("lab");
        let e = offers.open(sock("10.8.0.9:22"), Proto::Tcp).await.err();
        assert_eq!(e, Some(FlowError::Offline));
        assert!(fake.opened.lock().unwrap().is_empty());
    }

    /// 0013 §5: `@local` reaches an offer only with an allow rule of its own, and a deny wins.
    #[tokio::test]
    async fn the_local_policy_decides_what_the_proxies_reach() {
        let (offers, fake, _a) = offering(&[], 4);
        let e = offers.open(sock("10.8.0.9:22"), Proto::Tcp).await.err();
        assert!(matches!(e, Some(FlowError::Denied(_))), "{e:?}");
        let (offers, fake2, _b) = offering(&["@local -> 10.8.0.0/16:22/tcp"], 4);
        assert!(offers.open(sock("10.8.0.9:22"), Proto::Tcp).await.is_ok());
        let e = offers.open(sock("10.8.0.9:23"), Proto::Tcp).await.err();
        assert!(matches!(e, Some(FlowError::Denied(_))), "{e:?}");
        assert!(fake.opened.lock().unwrap().is_empty());
        assert_eq!(fake2.opened.lock().unwrap().len(), 1);
    }

    /// 0013 §5: beyond `--vpn-offer-max-flows` a new flow is refused, and a closed one
    /// frees its place.
    #[tokio::test]
    async fn flows_beyond_the_limit_are_refused_not_queued() {
        let (offers, _fake, _a) = offering(&["@local -> 10.8.0.0/16"], 1);
        let first = offers.open(sock("10.8.0.1:22"), Proto::Tcp).await.unwrap();
        let e = offers.open(sock("10.8.0.2:22"), Proto::Tcp).await.err();
        assert_eq!(e, Some(FlowError::Limit));
        drop(first);
        assert!(offers.open(sock("10.8.0.2:22"), Proto::Tcp).await.is_ok());
    }

    /// 0013 §8: with two sessions of one identity the newest serves new flows, and the older
    /// serves again when it goes.
    #[tokio::test]
    async fn the_newest_session_serves_new_flows() {
        let (offers, first, _a) = offering(&["@local -> 10.8.0.0/16"], 4);
        let second = Arc::new(Fake::default());
        let attached = offers.attach("lab", 2, second.clone());
        offers.open(sock("10.8.0.1:22"), Proto::Tcp).await.unwrap();
        assert_eq!(
            (
                first.opened.lock().unwrap().len(),
                second.opened.lock().unwrap().len()
            ),
            (0, 1)
        );
        drop(attached);
        offers.open(sock("10.8.0.1:22"), Proto::Tcp).await.unwrap();
        assert_eq!(first.opened.lock().unwrap().len(), 1);
    }

    /// 0013 §5: a client's refusal and a dial failure keep their texts, and each has its SOCKS5
    /// reply and HTTP status.
    #[tokio::test]
    async fn a_clients_answer_reaches_the_app_in_its_own_protocol() {
        let (offers, fake, _a) = offering(&["@local -> 10.8.0.0/16"], 4);
        *fake.fail.lock().unwrap() = Some(ChannelOpenFailure::Other {
            code: 1,
            reason: "vpn flow not allowed".into(),
        });
        let e = offers
            .open(sock("10.8.0.1:22"), Proto::Tcp)
            .await
            .err()
            .unwrap();
        assert_eq!(e, FlowError::Refused("vpn flow not allowed".into()));
        *fake.fail.lock().unwrap() = Some(ChannelOpenFailure::Other {
            code: 2,
            reason: "dial tcp 10.8.0.1:22: connect: connection refused".into(),
        });
        let e = offers
            .open(sock("10.8.0.1:22"), Proto::Tcp)
            .await
            .err()
            .unwrap();
        assert!(matches!(&e, FlowError::Failed(t) if t.contains("connection refused")));
        let table = [
            (FlowError::NotOffered, 3, 502),
            (FlowError::Reserved, 3, 502),
            (FlowError::Offline, 4, 502),
            (FlowError::Denied("x".into()), 2, 403),
            (FlowError::Limit, 1, 503),
            (FlowError::Refused("x".into()), 2, 403),
            (FlowError::Failed("x".into()), 4, 502),
        ];
        for (error, socks, http) in table {
            assert_eq!(
                (error.socks_code(), error.http_status()),
                (socks, http),
                "{error:?}"
            );
        }
    }
}
