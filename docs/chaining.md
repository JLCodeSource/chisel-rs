# Chaining chisel hops

How to reach a target through several chisel servers, through an outbound proxy, or through a
reverse SOCKS listener on another server, using only what Go chisel already does. Everything on
this page works between any mix of Go chisel and chisel-rs, and each pattern is tested in all four
client/server combinations by `conformance/chain_test.go` (test names are given with each
example).

The section at the end sketches a one-command `--chain` option for a later chisel-rs release.

## The two building blocks

A chain is several ordinary chisel clients, each reaching its server through the hop before it.
There are two ways to make a client go through an earlier hop:

- **A local remote of the earlier client** that forwards to the next server's port. The next client
  then connects to that local port as if it were the server:
  `chisel client http://127.0.0.1:<local port> …`.
- **A SOCKS remote of the earlier client** (the earlier server runs with `--socks5`). The next
  client uses it as its outbound proxy: `chisel client --proxy socks5://127.0.0.1:<port> …`.
  `socks://`, `socks5://` and `socks5h://` are the same (B-047). An HTTP CONNECT proxy works the same
  way with `--proxy http://…`.

The SOCKS form scales better: one SOCKS remote on a hop serves any number of later clients and
servers, and the next server's address is given where it is used, not baked into the earlier hop.

In every chain, **each hop is a separate SSH session, and the later ones run inside the earlier
ones**. The client of hop 2 does its own key exchange and authentication with server B *through*
hop 1, so server A only ever sees encrypted bytes between that client and B. Each hop is
authenticated on its own (`--auth`, `--authfile`), and each server's host key can be pinned on its
own (`--fingerprint`), even when the server is only reachable through another hop.

## Patterns

The examples use placeholder hosts: `a.example`, `b.example` and `c.example` for chisel servers,
`target.internal:5432` for the service you want to reach. Ports on `127.0.0.1` are free local
ports.

### 1. Two hops through a local remote

```
app -> client 2 -> [client 1 -> server A] -> server B -> target
```

```sh
# server A: an ordinary server
chisel server --port 8080

# server B: an ordinary server, reachable only from A's network
chisel server --port 9090

# client 1: forward local port 7001 to server B, through server A
chisel client https://a.example:8080 127.0.0.1:7001:b.internal:9090

# client 2: connect to server B through that port, and forward the target
chisel client http://127.0.0.1:7001 127.0.0.1:5432:target.internal:5432
```

`app` connects to `127.0.0.1:5432`. Client 2 talks plain `http://` to its local port, but the bytes
are still SSH-encrypted end to end to server B. If B serves TLS, use `https://127.0.0.1:7001` and,
for a certificate that names `b.example`, client 2's `--sni b.example` (or `--hostname`).

Tested by `TestChainThroughALocalRemote`.

### 2. Two hops through a SOCKS remote

```
app -> client 2 --proxy socks5:// -> [client 1 SOCKS -> server A] -> server B -> target
```

```sh
chisel server --port 8080 --socks5                     # server A
chisel server --port 9090                              # server B

# client 1: a SOCKS5 proxy on 127.0.0.1:1080 that exits at server A
chisel client https://a.example:8080 127.0.0.1:1080:socks

# client 2: reach server B through that proxy
chisel client --proxy socks5://127.0.0.1:1080 https://b.internal:9090 \
  127.0.0.1:5432:target.internal:5432
```

Tested by `TestChainThroughASocksRemote`.

### 3. Three hops

Repeat pattern 2: each hop's client uses the previous hop's SOCKS remote as its proxy.

```sh
chisel server --port 8080 --socks5                     # server A
chisel server --port 9090 --socks5                     # server B (behind A)
chisel server --port 7070                              # server C (behind B)

chisel client https://a.example:8080 127.0.0.1:1080:socks
chisel client --proxy socks5://127.0.0.1:1080 https://b.internal:9090 127.0.0.1:1081:socks
chisel client --proxy socks5://127.0.0.1:1081 https://c.internal:7070 \
  127.0.0.1:5432:target.internal:5432
```

Tested by `TestChainThreeHopsTCP`.

### 4. UDP through two or three hops

UDP remotes (`…/udp`) work at the end of any chain. The datagrams travel inside the chained TCP
connections and leave as UDP at the last server.

```sh
# after hops as in pattern 2 or 3:
chisel client --proxy socks5://127.0.0.1:1081 https://c.internal:7070 \
  127.0.0.1:5353:dns.internal:53/udp
```

Tested by `TestChainUDPThroughTwoHops` and `TestChainUDPThroughThreeHops`. Only the last hop carries
UDP: the hops before it carry the chained client's TCP connection. Every hop adds latency to each
datagram. Datagrams are delivered reliably and in order inside the chain, so a lost packet on any hop
delays the ones behind it (see "Costs" below).

### 5. Behind an HTTP proxy, then further hops

The first client can itself sit behind a corporate proxy:

```sh
chisel client --proxy http://proxy.corp:3128 https://a.example:8080 127.0.0.1:1080:socks
chisel client --proxy socks5://127.0.0.1:1080 https://b.internal:9090 \
  127.0.0.1:5432:target.internal:5432
```

`--proxy http://user:pass@proxy.corp:3128` passes proxy credentials. Tested by
`TestChainBehindAnHTTPProxyThenASocksHop`, plus the single-hop proxy tests in
`conformance/client_flags_test.go`.

### 6. Reverse SOCKS through two servers

A machine inside a network that cannot accept connections (client X) offers a SOCKS proxy that
exits from *its* network, on server B. You reach it from elsewhere through server A.

```
socks client -> client Y -> server A -> [B's reverse SOCKS port] -> server B -> client X -> target
```

```sh
chisel server --port 9090 --reverse                    # server B
chisel server --port 8080                              # server A, can reach B's network

# client X, inside the target network: SOCKS on B's 127.0.0.1:1080, exiting at X
chisel client https://b.example:9090 R:127.0.0.1:1080:socks

# client Y: forward a local port to B's reverse SOCKS port, through server A
chisel client https://a.example:8080 127.0.0.1:1080:b.internal:1080

# then, on Y's machine:
curl --socks5-hostname 127.0.0.1:1080 http://target.internal/
```

Here server A must be able to reach B's reverse SOCKS port, which in this example is on
`127.0.0.1` on B. If A and B are different machines, bind it to an address A can reach
(`R:0.0.0.0:1080:socks`, or a private interface), and limit who can use it with B's firewall.
Tested by `TestChainReverseSocksThroughTwoServers`.

## Access control along a chain

Each server enforces its own `--authfile` on the destinations its clients ask for:

- In pattern 1, server A must allow `b.internal:9090` for client 1's user.
- In patterns 2 and 3, a SOCKS remote is checked against the token `socks` (`^socks$` in the
  authfile), and the destinations requested through it are not checked one by one. So any client
  that can use a hop's SOCKS port can reach anything that server can reach. Prefer explicit
  remotes (pattern 1) where that matters, or keep SOCKS ports bound to `127.0.0.1` on machines
  you control.
- The last server checks the final destination (`target.internal:5432`) as usual.

## Costs

- **Latency** adds up: every hop is at least one more network round trip, and the TCP and SSH
  handshakes of hop *n* run through hops 1 to *n−1*. `Connected` on a deep chain takes noticeably
  longer than on one hop.
- **CPU**: data on hop *k* is encrypted once per SSH session it is nested in, so the first hop of a
  three-hop chain carries triple encryption. AES-GCM is cheap with hardware support, but it is
  not free.
- **TCP over TCP**: each hop is a TCP connection carrying the next one, so loss on any hop stalls
  everything behind it. That is fine for interactive use and bulk transfers on good links. It is
  poor for real-time UDP. The QUIC data path ([decision 0008](decisions/0008-quic-data-path.md))
  is the planned improvement for a single hop.
- **Restarts**: if a hop's client or server restarts, every session behind it drops. The clients
  further along reconnect by themselves (their normal retry loop), in order, once the earlier hop is
  back.

### Measured overhead

The Bench workflow's `chain` input measures chisel-rs (rust-rust) over chains of one, two and three
hops built as in [pattern 3](#3-three-hops): each extra hop is a `--socks5` server plus a client
with a `socks` remote, and each later client reaches its server through the previous hop's SOCKS
remote (`conformance/cmd/bench`, `-chain 1,2,3`; see its README). Earlier hops are up before the
measured client starts. Ratios are against one hop in the same run, so they are comparable even
though absolute numbers vary between runners.

Run [47244665596](https://github.com/JLCodeSource/chisel-rs/actions/runs/47244665596), 4 December
2026, GitHub-hosted `ubuntu-latest` (4 vCPU), 7 interleaved iterations, median (p95):

| Metric | 1 hop | 2 hops | 3 hops | 2 / 1 | 3 / 1 |
|---|---:|---:|---:|---:|---:|
| `connect_ms` (local port bound) | 1.86 (1.99) | 1.97 (5.59) | 1.94 (2.05) | 1.06x | 1.04x |
| `tunnel_ready_ms` (first request through) | 4.32 (4.62) | 5.59 (6.61) | 7.20 (7.43) | 1.29x | 1.67x |
| `latency_median_ms` (1 B-1 KB requests) | 0.19 (0.20) | 0.31 (0.31) | 0.42 (0.43) | 1.59x | 2.21x |
| `latency_p95_ms` | 0.22 (0.23) | 0.35 (0.36) | 0.47 (0.49) | 1.54x | 2.10x |
| `throughput_1MB_MBps` | 476 (503) | 297 (323) | 243 (260) | 0.62x | 0.51x |
| `throughput_10MB_MBps` | 851 (951) | 545 (558) | 366 (380) | 0.64x | 0.43x |
| `throughput_100MB_MBps` | 1072 (1120) | 643 (654) | 448 (450) | 0.60x | 0.42x |
| `concurrent_total_ms` (50 × 100 KB) | 14.5 (14.9) | 18.6 (19.8) | 23.2 (26.0) | 1.29x | 1.60x |
| `total_cpu_s` (every chisel process) | 0.31 (0.33) | 0.62 (0.64) | 0.95 (0.97) | 1.97x | 3.01x |

What it shows:

- **Set-up**: binding the local port does not depend on the chain (`connect_ms` is flat). The
  session through the chain, `tunnel_ready_ms`, costs about 1.4 ms more per hop here: the nested
  TCP and SSH handshakes.
- **Latency** grows linearly, about 0.12 ms per hop for a small request on loopback.
- **Throughput** of one bulk transfer falls to about 0.6x at two hops and 0.4x at three, and the
  **CPU** of the whole chain grows in proportion to the hop count (about 2x and 3x): every hop is
  one more SSH session encrypting the data, and all of them run on the same four cores here.

What it does not show: every hop runs on one machine over loopback, so there is no network round
trip per hop. On real links each hop adds its own RTT to set-up and to every request, which will
usually outweigh the per-hop processing measured here, and each machine carries only its own
hop's CPU.

## Phase 2 (sketch): one command for a whole chain

Today a chain is one process per hop, started in order, each with its own flags. A later chisel-rs
release could build the whole chain from one client invocation, like OpenSSH's `ProxyJump`
(`ssh -J`):

```sh
chisel client --chain https://a.example:8080,https://b.internal:9090 \
  https://c.internal:7070 127.0.0.1:5432:target.internal:5432
```

- **How it would work.** The client connects to A as usual. For each next hop it opens an ordinary
  `chisel` channel to that hop's `host:port` through the previous session (exactly what a forward
  remote does), and runs the next WebSocket and SSH session *inside that channel*, in the same
  process. No local ports, no SOCKS, no extra processes.
- **What each server sees**: a normal chisel client, and on the earlier hops a normal channel to the
  next server's address (which their authfile must allow, as in pattern 1). Nothing changes on the
  wire. So against decision [0005](decisions/0005-extension-mode.md), a `--chain` client is
  **compatible with Go chisel servers on every hop** and needs no capability negotiation. Whether
  the flag should still be gated behind `--extended` is a policy question for the maintainer: 0005
  §1 gates extension *features*, and this is a client-only convenience with no new wire behaviour.
- **Per-hop settings.** Authentication, `--fingerprint`, headers, TLS options and keepalive
  differ per hop. A list in one flag cannot carry them all readably, so the real interface is
  probably a chain file:

  ```toml
  [[hop]]
  server = "https://a.example:8080"
  auth = "alice:…"            # or an identity key (decision 0006)
  fingerprint = "…"

  [[hop]]
  server = "https://b.internal:9090"
  fingerprint = "…"
  ```

  `--chain` would then take either a comma-separated list of servers (no per-hop options) or
  `@file`.
- **Reconnects**: one process owns the whole chain, so it can rebuild only the hops that broke, and
  log the chain as one thing (`hop 2/3 (b.internal:9090): Connected`).
- **Embedding**: the chain would belong in `client::Config` (decision 0004), so the GUI
  (crs-10g.8) can configure it as one list.

Filed as its own bead for design and implementation. The Bench case for chain overhead (one hop
against two and three hops, rust-rust, on GitHub-hosted runners) is filed separately.
