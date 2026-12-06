//! The owned-offer registry of the reverse VPN (decision 0013 §3, §7, §8): which identity
//! owns which offered prefix, with overlap refusal, reserved prefixes and a hold time after
//! the owner goes offline. chisel-rs only; nothing here touches the wire.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Rule;
    use crate::prefix::Prefix;
    use std::net::IpAddr;
    use std::time::{Duration, Instant};

    const HOLD: Duration = Duration::from_secs(600);

    fn offer(s: &str) -> Offer {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn offers(list: &[&str]) -> Vec<Offer> {
        list.iter().map(|s| offer(s)).collect()
    }

    fn rules(list: &[&str]) -> Vec<Rule> {
        list.iter().map(|s| s.parse().unwrap()).collect()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn net(s: &str) -> Prefix {
        s.parse().unwrap()
    }

    fn limits() -> Limits {
        Limits {
            pool: vec![net("100.64.0.0/10"), net("fd00:64::/48")],
            local: vec![ip("203.0.113.7")],
        }
    }

    /// A registry whose identities `office` and `home` are connected, and who may offer
    /// what `authorised` says.
    fn declare(
        reg: &mut Registry,
        who: &str,
        list: &[&str],
        authorised: &[&str],
        now: Instant,
    ) -> Declared {
        reg.declare(who, offers(list), &rules(authorised), &limits(), now)
    }

    fn accepted(d: &Declared) -> Vec<String> {
        d.accepted.iter().map(|o| o.to_string()).collect()
    }

    fn refused(d: &Declared) -> Vec<(String, &'static str)> {
        d.refused
            .iter()
            .map(|(o, r)| (o.to_string(), r.code.as_str()))
            .collect()
    }

    /// 0013 §2: `NET[:PORTS][/PROTO]`, a canonical prefix, no source.
    #[test]
    fn an_offer_reads_as_a_rule_destination() {
        assert_eq!(offer("192.168.1.0/24").to_string(), "192.168.1.0/24");
        assert_eq!(
            offer("192.168.1.0/24:22,443/tcp").to_string(),
            "192.168.1.0/24:22,443/tcp"
        );
        assert_eq!(offer("10.*"), offer("10.0.0.0/8"));
        for bad in ["*", "ops -> 10.0.0.0/8", "example.com", "10.0.0.1/8"] {
            assert!(bad.parse::<Offer>().is_err(), "{bad}");
        }
    }

    #[test]
    fn an_offer_allows_its_ports_and_protocol() {
        let o = offer("192.168.1.0/24:22,443/tcp");
        assert!(o.allows(22, Proto::Tcp) && o.allows(443, Proto::Tcp));
        assert!(!o.allows(22, Proto::Udp) && !o.allows(80, Proto::Tcp));
        let all = offer("10.0.0.0/8");
        assert!(all.allows(1, Proto::Udp) && all.allows(65535, Proto::Tcp));
    }

    /// §3: accepted only wholly inside one `offer` rule, with ports and protocol a subset.
    #[test]
    fn an_offer_must_lie_inside_an_authorising_rule() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let rules_ = ["192.168.1.0/24:22,443,3389/tcp", "10.9.0.0/16"];
        let d = declare(
            &mut reg,
            "office",
            &[
                "192.168.1.0/24:22/tcp",
                "192.168.1.0/25",
                "192.168.1.0/24:22/udp",
                "192.168.1.0/24:22,80/tcp",
                "192.168.0.0/16",
                "10.9.1.0/24:443",
                "172.16.0.0/12",
            ],
            &rules_,
            now,
        );
        assert_eq!(accepted(&d), ["192.168.1.0/24:22/tcp", "10.9.1.0/24:443"]);
        assert_eq!(
            refused(&d),
            [
                ("192.168.1.0/25".to_owned(), "not-authorised"),
                ("192.168.1.0/24:22/udp".to_owned(), "not-authorised"),
                ("192.168.1.0/24:22,80/tcp".to_owned(), "not-authorised"),
                ("192.168.0.0/16".to_owned(), "not-authorised"),
                ("172.16.0.0/12".to_owned(), "not-authorised"),
            ]
        );
        let none = declare(&mut reg, "office", &["10.9.0.0/16"], &[], now);
        assert_eq!(
            refused(&none),
            [("10.9.0.0/16".to_owned(), "not-authorised")]
        );
    }

    /// §3 `invalid`: default routes, the pool, the server's own address, unspecified and
    /// multicast ranges, and internal blocks unless the whole offer lies inside one.
    #[test]
    fn some_offers_are_invalid_even_when_authorised() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let d = declare(
            &mut reg,
            "office",
            &[
                "0.0.0.0/0",
                "::/0",
                "100.64.5.0/24",
                "100.64.0.0/9",
                "fd00:64::/64",
                "203.0.113.7/32",
                "224.0.0.0/4",
                "ff02::/16",
                "0.0.0.0/32",
                "127.0.0.0/7",
                "169.254.0.0/15",
                "192.168.1.0/24",
            ],
            &["*"],
            now,
        );
        assert_eq!(accepted(&d), ["192.168.1.0/24"]);
        assert!(
            d.refused.iter().all(|(_, r)| r.code == Code::Invalid),
            "{:?}",
            d.refused
        );
        assert_eq!(d.refused.len(), 11);
        // Loopback and metadata are offerable when a rule names them, wholly inside the block.
        let named = declare(
            &mut reg,
            "office",
            &["127.0.0.1/32:8080/tcp", "169.254.169.254/32"],
            &["127.0.0.1/32:8080/tcp", "169.254.169.254/32"],
            now,
        );
        assert_eq!(
            accepted(&named),
            ["127.0.0.1/32:8080/tcp", "169.254.169.254/32"]
        );
        let broad = declare(&mut reg, "office", &["127.0.0.0/7"], &["127.0.0.0/7"], now);
        assert_eq!(refused(&broad), [("127.0.0.0/7".to_owned(), "invalid")]);
    }

    /// §7: the second claimant of an overlapping prefix is refused, and the refusal
    /// carries the owner for the server log but not for the offerer's reason.
    #[test]
    fn overlap_is_refused_to_the_second_claimant() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        reg.connect("home", now);
        let first = declare(
            &mut reg,
            "office",
            &["192.168.1.0/24", "10.9.0.0/16"],
            &["*"],
            now,
        );
        assert_eq!(accepted(&first), ["192.168.1.0/24", "10.9.0.0/16"]);
        for (claim, why) in [
            ("192.168.1.0/24", "equal"),
            ("192.168.1.0/25", "contained"),
            ("192.168.0.0/16", "containing"),
            ("10.9.4.0/24:22", "contained, other ports"),
        ] {
            let d = declare(&mut reg, "home", &[claim, "172.20.0.0/16"], &["*"], now);
            assert_eq!(refused(&d), [(claim.to_owned(), "overlap")], "{why}");
            assert_eq!(
                accepted(&d),
                ["172.20.0.0/16"],
                "{why}: its other offers are unaffected"
            );
            let (_, refusal) = &d.refused[0];
            assert_eq!(refusal.owner.as_deref(), Some("office"));
            assert!(!refusal.reason.contains("office"), "{}", refusal.reason);
            assert_eq!(refusal.reason, "overlaps an offer by another identity");
        }
        assert_eq!(
            reg.route(ip("192.168.1.5"), now),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/24")
            }
        );
        // IPv4 and IPv6 are separate spaces.
        let v6 = declare(&mut reg, "home", &["fd12::/16"], &["*"], now);
        assert_eq!(accepted(&v6), ["fd12::/16"]);
    }

    /// An identity's own offers merge, and its later request replaces its earlier one.
    #[test]
    fn an_identitys_offers_merge_and_are_replaced_by_its_next_request() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        reg.connect("office", now);
        let d = declare(
            &mut reg,
            "office",
            &["10.0.0.0/8", "10.1.0.0/16:22"],
            &["*"],
            now,
        );
        assert_eq!(accepted(&d).len(), 2);
        assert!(d.refused.is_empty());
        let d = declare(&mut reg, "office", &["10.1.0.0/16:22"], &["*"], now);
        assert_eq!(accepted(&d), ["10.1.0.0/16:22"]);
        assert_eq!(
            reg.route(ip("10.2.0.1"), now),
            Route::Unoffered,
            "the first set was released"
        );
        reg.connect("home", now);
        let home = declare(&mut reg, "home", &["10.2.0.0/16"], &["*"], now);
        assert_eq!(accepted(&home), ["10.2.0.0/16"]);
    }

    /// §8: every destination any identity's `offer` rule authorises is reserved: unowned,
    /// it fails at once and is never sent to the server's own egress.
    #[test]
    fn reserved_prefixes_are_never_unoffered() {
        let mut reg = Registry::new(HOLD);
        let now = Instant::now();
        assert_eq!(reg.route(ip("192.168.1.5"), now), Route::Unoffered);
        reg.set_reserved(vec![net("192.168.1.0/24"), net("fd12::/16")]);
        assert_eq!(reg.route(ip("192.168.1.5"), now), Route::Reserved);
        assert_eq!(reg.route(ip("fd12::5"), now), Route::Reserved);
        assert_eq!(reg.route(ip("192.168.2.5"), now), Route::Unoffered);
        reg.connect("office", now);
        declare(
            &mut reg,
            "office",
            &["192.168.1.0/25"],
            &["192.168.1.0/24"],
            now,
        );
        assert_eq!(
            reg.route(ip("192.168.1.5"), now),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/25")
            }
        );
        assert_eq!(
            reg.route(ip("192.168.1.200"), now),
            Route::Reserved,
            "the rest stays reserved"
        );
    }

    /// §8: ownership outlives the last session for the hold time; flows fail at once
    /// meanwhile; the claim is then released.
    #[test]
    fn ownership_is_held_while_the_owner_is_offline() {
        let mut reg = Registry::new(HOLD);
        let t0 = Instant::now();
        reg.set_reserved(vec![net("192.168.1.0/24")]);
        reg.connect("office", t0);
        declare(
            &mut reg,
            "office",
            &["192.168.1.0/24"],
            &["192.168.1.0/24"],
            t0,
        );
        reg.connect("office", t0);
        reg.disconnect("office", t0 + Duration::from_secs(1));
        let owned = Route::Owned {
            owner: "office".into(),
            offer: offer("192.168.1.0/24"),
        };
        assert_eq!(
            reg.route(ip("192.168.1.5"), t0 + Duration::from_secs(2)),
            owned,
            "one session left"
        );
        let gone = t0 + Duration::from_secs(10);
        reg.disconnect("office", gone);
        assert_eq!(
            reg.route(ip("192.168.1.5"), gone),
            Route::Offline {
                owner: "office".into()
            }
        );
        reg.connect("home", gone);
        let blocked = declare(
            &mut reg,
            "home",
            &["192.168.1.0/24"],
            &["*"],
            gone + HOLD / 2,
        );
        assert_eq!(
            refused(&blocked),
            [("192.168.1.0/24".to_owned(), "overlap")],
            "still owned"
        );
        let after = gone + HOLD;
        assert_eq!(
            reg.route(ip("192.168.1.5"), after - Duration::from_secs(1)),
            Route::Offline {
                owner: "office".into()
            }
        );
        assert_eq!(
            reg.route(ip("192.168.1.5"), after),
            Route::Reserved,
            "released"
        );
        let taken = declare(&mut reg, "home", &["192.168.1.0/24"], &["*"], after);
        assert_eq!(accepted(&taken), ["192.168.1.0/24"]);
    }

    /// §8: the owner reconnecting inside the hold retakes its offers without a refusal.
    #[test]
    fn the_owner_retakes_its_offers_on_reconnect() {
        let mut reg = Registry::new(HOLD);
        let t0 = Instant::now();
        reg.connect("office", t0);
        declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], t0);
        reg.disconnect("office", t0);
        let back = t0 + HOLD / 2;
        reg.connect("office", back);
        assert_eq!(
            reg.route(ip("192.168.1.5"), back),
            Route::Owned {
                owner: "office".into(),
                offer: offer("192.168.1.0/24")
            }
        );
        let again = declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], back);
        assert_eq!(accepted(&again), ["192.168.1.0/24"]);
        assert!(again.refused.is_empty());
        // The old timer no longer applies.
        let later = t0 + HOLD * 2;
        assert!(matches!(
            reg.route(ip("192.168.1.5"), later),
            Route::Owned { .. }
        ));
    }

    /// A hold of zero releases at once; `Code` has the §2 spellings.
    #[test]
    fn a_zero_hold_releases_at_once_and_codes_are_spelt_as_on_the_wire() {
        let mut reg = Registry::new(Duration::ZERO);
        let t0 = Instant::now();
        reg.connect("office", t0);
        declare(&mut reg, "office", &["192.168.1.0/24"], &["*"], t0);
        reg.disconnect("office", t0);
        assert_eq!(reg.route(ip("192.168.1.5"), t0), Route::Unoffered);
        let codes: Vec<_> = [Code::NotAuthorised, Code::Overlap, Code::Invalid]
            .iter()
            .map(|c| c.as_str())
            .collect();
        assert_eq!(codes, ["not-authorised", "overlap", "invalid"]);
    }
}
