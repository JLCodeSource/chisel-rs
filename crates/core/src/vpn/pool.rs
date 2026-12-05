//! The server's VPN address pool and the addresses it gives each identity (decision 0007 §3).
//!
//! The pool is one IPv4 and one IPv6 prefix. By default both are drawn from a seed, the
//! server's key fingerprint: a `/16` inside `100.64.0.0/10` and a ULA `/48` inside `fd00::/8`.
//! So each server has its own pool, which rarely collides with Tailscale's or a CGNAT's, and
//! the pool stays the same across restarts for as long as the key does. `--vpn-pool` replaces
//! either family.
//!
//! An identity's address is derived from its name, so it is the same on every connection and
//! every restart. A static address in the identities file takes precedence, and collisions are
//! resolved by probing the next free address.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::prefix::Prefix;

/// The server's address pool: one IPv4 and one IPv6 prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pool {
    pub v4: Prefix,
    pub v6: Prefix,
}

/// One identity's VPN addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addresses {
    pub v4: Ipv4Addr,
    pub v6: Ipv6Addr,
}

/// What an identity asks of the pool: its name, and its static addresses, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub v4: Option<Ipv4Addr>,
    pub v6: Option<Ipv6Addr>,
}

impl Pool {
    /// The default pool of a server whose key fingerprint is `seed`.
    pub fn derived(seed: &str) -> Pool {
        let _ = seed;
        unimplemented!()
    }

    /// This pool with the prefixes of `--vpn-pool` in place of the defaults: at most one per
    /// family, IPv4 `/8` to `/30`, IPv6 `/16` to `/126`.
    pub fn with(self, prefixes: &[String]) -> Result<Pool, String> {
        let _ = prefixes;
        unimplemented!()
    }

    /// The addresses of every identity in `wanted`, or why they cannot be given.
    pub fn assign(&self, wanted: &[Wanted]) -> Result<BTreeMap<String, Addresses>, String> {
        let _ = wanted;
        unimplemented!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Prefix {
        s.parse().unwrap()
    }

    fn wanted(name: &str) -> Wanted {
        Wanted {
            name: name.into(),
            v4: None,
            v6: None,
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    const SEED: &str = "SHA256:ImeaCeXCgRwI5kuOoQK4nPdu6fW0yr/ldn2dGIGaUuE";

    /// 0007 §3, review answer 2: a `/16` inside `100.64.0.0/10` and a ULA `/48`, drawn from the
    /// seed, so the same key gives the same pool on every start.
    #[test]
    fn the_default_pool_is_a_slash_16_of_100_64_slash_10_and_a_ula_slash_48() {
        let pool = Pool::derived(SEED);
        assert_eq!(pool, Pool::derived(SEED), "the same seed, the same pool");
        assert_eq!(pool.v4.len(), 16);
        assert!(p("100.64.0.0/10").covers(&pool.v4), "{}", pool.v4);
        assert_eq!(pool.v6.len(), 48);
        assert!(p("fd00::/8").covers(&pool.v6), "{}", pool.v6);
    }

    #[test]
    fn different_seeds_spread_over_the_shared_address_space() {
        let v4: BTreeSet<Prefix> = (0..200)
            .map(|i| Pool::derived(&format!("seed {i}")).v4)
            .collect();
        assert!(v4.len() > 40, "only {} of the 64 /16s", v4.len());
        let v6: BTreeSet<Prefix> = (0..200)
            .map(|i| Pool::derived(&format!("seed {i}")).v6)
            .collect();
        assert_eq!(v6.len(), 200);
    }

    #[test]
    fn vpn_pool_replaces_each_family_it_names() {
        let pool = Pool::derived(SEED);
        let v4 = pool.with(&strings(&["10.99.0.0/16"])).unwrap();
        assert_eq!((v4.v4, v4.v6), (p("10.99.0.0/16"), pool.v6));
        let both = pool
            .with(&strings(&["fd12:3456:789a::/48", "10.99.0.0/24"]))
            .unwrap();
        assert_eq!(
            (both.v4, both.v6),
            (p("10.99.0.0/24"), p("fd12:3456:789a::/48"))
        );
        assert_eq!(pool.with(&[]).unwrap(), pool);
    }

    #[test]
    fn a_bad_vpn_pool_is_refused_with_the_reason() {
        let pool = Pool::derived(SEED);
        let err = |list: &[&str]| pool.with(&strings(list)).unwrap_err();
        assert_eq!(
            err(&["10.0.0.0/16", "10.1.0.0/16"]),
            "--vpn-pool: two IPv4 prefixes, 10.0.0.0/16 and 10.1.0.0/16; give at most one"
        );
        assert_eq!(
            err(&["fd00::/48", "fd01::/48"]),
            "--vpn-pool: two IPv6 prefixes, fd00::/48 and fd01::/48; give at most one"
        );
        assert_eq!(
            err(&["10.0.0.4/31"]),
            "--vpn-pool: 10.0.0.4/31 is too small; an IPv4 pool is /8 to /30"
        );
        assert_eq!(
            err(&["10.0.0.0/7"]),
            "--vpn-pool: 10.0.0.0/7 is too large; an IPv4 pool is /8 to /30"
        );
        assert_eq!(
            err(&["fd00::/127"]),
            "--vpn-pool: fd00::/127 is too small; an IPv6 pool is /16 to /126"
        );
        assert_eq!(
            err(&["fd00::/8"]),
            "--vpn-pool: fd00::/8 is too large; an IPv6 pool is /16 to /126"
        );
        assert_eq!(
            err(&["10.0.0.1/16"]),
            "--vpn-pool: invalid prefix \"10.0.0.1/16\": address has bits set beyond the prefix length"
        );
    }

    /// An identity's address follows from its name: the same on every connection and
    /// restart, and inside the pool, never its network or broadcast address.
    #[test]
    fn an_identity_address_is_derived_from_its_name() {
        let pool = Pool::derived(SEED);
        let all = pool.assign(&[wanted("alice"), wanted("bob")]).unwrap();
        let alice = all["alice"];
        assert!(pool.v4.contains(IpAddr::V4(alice.v4)), "{}", alice.v4);
        assert!(pool.v6.contains(IpAddr::V6(alice.v6)), "{}", alice.v6);
        assert_ne!(alice, all["bob"]);
        let again = pool.assign(&[wanted("alice")]).unwrap();
        assert_eq!(
            again["alice"], alice,
            "the same with other identities around"
        );
    }

    #[test]
    fn a_small_pool_never_gives_its_network_or_broadcast_address() {
        let pool = Pool::derived(SEED)
            .with(&strings(&["10.0.0.0/30", "fd00::/126"]))
            .unwrap();
        let all = pool.assign(&[wanted("a"), wanted("b")]).unwrap();
        let v4: BTreeSet<Ipv4Addr> = all.values().map(|a| a.v4).collect();
        assert_eq!(
            v4,
            BTreeSet::from([Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2)])
        );
        assert!(
            all.values()
                .all(|a| a.v6 != "fd00::".parse::<Ipv6Addr>().unwrap())
        );
        assert_eq!(
            pool.assign(&[wanted("a"), wanted("b"), wanted("c")])
                .unwrap_err(),
            "vpn pool 10.0.0.0/30 has no address left for identity \"c\""
        );
    }

    /// A static address is kept, and a derived one that would collide with it moves on.
    #[test]
    fn static_addresses_come_first_and_derived_ones_probe_past_them() {
        let pool = Pool::derived(SEED);
        let derived = pool.assign(&[wanted("bob")]).unwrap()["bob"];
        let alice = Wanted {
            name: "alice".into(),
            v4: Some(derived.v4),
            v6: Some(derived.v6),
        };
        let all = pool.assign(&[alice, wanted("bob")]).unwrap();
        assert_eq!(all["alice"], derived, "alice's static addresses");
        assert_ne!(all["bob"].v4, derived.v4);
        assert_ne!(all["bob"].v6, derived.v6);
        assert!(pool.v4.contains(IpAddr::V4(all["bob"].v4)));
    }

    #[test]
    fn a_bad_static_address_is_refused_with_the_identity() {
        let pool = Pool::derived(SEED)
            .with(&strings(&["10.9.0.0/16", "fd00:1::/48"]))
            .unwrap();
        let with = |name: &str, v4: Option<&str>, v6: Option<&str>| Wanted {
            name: name.into(),
            v4: v4.map(|a| a.parse().unwrap()),
            v6: v6.map(|a| a.parse().unwrap()),
        };
        let err = |wanted: &[Wanted]| pool.assign(wanted).unwrap_err();
        assert_eq!(
            err(&[with("alice", Some("10.8.0.1"), None)]),
            "identity \"alice\": vpn address4 10.8.0.1 is outside the pool 10.9.0.0/16"
        );
        assert_eq!(
            err(&[with("alice", None, Some("fd00:2::1"))]),
            "identity \"alice\": vpn address6 fd00:2::1 is outside the pool fd00:1::/48"
        );
        assert_eq!(
            err(&[with("alice", Some("10.9.0.0"), None)]),
            "identity \"alice\": vpn address4 10.9.0.0 is the pool's network address"
        );
        assert_eq!(
            err(&[with("alice", Some("10.9.255.255"), None)]),
            "identity \"alice\": vpn address4 10.9.255.255 is the pool's broadcast address"
        );
        assert_eq!(
            err(&[with("alice", None, Some("fd00:1::"))]),
            "identity \"alice\": vpn address6 fd00:1:: is the pool's network address"
        );
        assert_eq!(
            err(&[
                with("alice", Some("10.9.0.7"), None),
                with("bob", Some("10.9.0.7"), None)
            ]),
            "identity \"bob\": vpn address4 10.9.0.7 is already \"alice\"'s"
        );
        assert_eq!(
            err(&[
                with("alice", None, Some("fd00:1::7")),
                with("bob", None, Some("fd00:1::7"))
            ]),
            "identity \"bob\": vpn address6 fd00:1::7 is already \"alice\"'s"
        );
    }
}
