# Chaining chisel hops

How to reach a target through several chisel servers, through an outbound proxy, or through a
reverse SOCKS listener on another server, using only what Go chisel already does. Everything on
this page works between any mix of Go chisel and chisel-rs, and each pattern is tested in all four
client/server combinations by `conformance/chain_test.go` (test names are given with each
example).

A chisel-rs client can also build a whole chain from one command, `--chain`, like `ssh -J`; see
[the last section](#one-command-for-a-whole-chain) ([decision 0012](decisions/0012-one-command-chains.md)).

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
  further along reconnect by themselves, but each on its own backoff (1 s doubling to
  `--max-retry-interval`, 5 min by default). While the earlier hop is down, a later client still
  reaches the earlier client's local port, waits up to `SSH_WAIT` (35 s) for its tunnel, fails and
  backs off again. So once the earlier hop is back, a later one may first sit out the backoff it
  built up meanwhile. Lower `--max-retry-interval` on the later clients if that matters. The
  one-command chain below waits for the earlier hop instead.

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

## One command for a whole chain

A chisel-rs client builds the whole chain from one invocation, like OpenSSH's `ProxyJump`
(`ssh -J`). It is a chisel-rs extension, so it needs `--extended`
([decision 0012](decisions/0012-one-command-chains.md)):

```sh
chisel client --extended --chain https://a.example:8080,https://b.internal:9090 \
  https://c.internal:7070 127.0.0.1:5432:target.internal:5432
```

`--chain` lists the **jump hops** in order. The usual `<server>` argument is the last hop, and the
remotes are the last hop's, as for a single client. Each next hop's WebSocket and SSH session
runs inside an ordinary `chisel` channel of the hop before it. **Every server is plain chisel**: Go
chisel and chisel-rs without `--extended` both work at every hop. One process holds the whole
chain, and it opens no local ports for it.

- **What each server sees.** A jump hop declares where it goes as a `stdio` remote,
  `stdio:<next host:port>`. So the server checks the jump against the user's `--authfile` when the
  session opens, and shows it in its `Open (… remotes=stdio:b.internal:9090)` line. To allow it,
  grant that user the next server's `host:port`, as for pattern 1
  (`^b\.internal:9090$`).
- **Settings in the list form.** The list hops inherit only `--tls-ca` and `--tls-skip-verify`.
  The client's `--auth`, `--fingerprint`, `--header`, `--hostname`, `--sni` and `--tls-cert`/`--tls-key`
  apply to the last hop only. `--proxy` is how this machine reaches the **first** hop.
- **Logs.** A jump hop's lines carry its hop, e.g. `client: hop#1(a.example:8080): Connected …`.
  The last hop logs exactly what a single client logs.
- **Reconnects.** If a hop drops, every hop after it drops too, and waits for it to come back
  instead of backing off on its own. That wait does not count against `--max-retry-count`. As
  soon as the earlier hop is up, the later ones reconnect.
- **Up to 16** jump hops.

### Per-hop settings: a chain file

`--chain @path` reads the jump hops from a JSON file. Each hop takes the same settings, with the
same checks and error texts, as `chisel client`'s flags:

```json
{
  "hops": [
    {
      "server": "https://a.example:8080",
      "auth_env": "CHAIN_A_AUTH",
      "fingerprint": "rHb55mcxf6vSckL2AezFV09rLs7pfPpavVu++MF7AhQ=",
      "headers": ["X-Team: ops"],
      "keepalive": "25s",
      "tls": { "ca": "/etc/chisel/ca.pem" }
    },
    {
      "server": "https://b.internal:9090",
      "auth": "bob:secret",
      "hostname": "b.example",
      "tls": { "skip_verify": false, "cert": "b.crt", "key": "b.key", "sni": "b.example" }
    }
  ]
}
```

- Fields: `server` (required), `auth` or `auth_env` (the name of an environment variable holding
  `user:pass`; not both), `fingerprint`, `headers`, `hostname` (the `Host` header and TLS name, like
  `--hostname`), `keepalive`, and `tls` with `skip_verify`, `ca`, `cert`, `key` and `sni`.
- The file is strict: an unknown field is an error, so a typo fails rather than being ignored.
  Errors name the file and the hop: `chain file chain.json: hop 2: unknown field \`proxy\``.
- The file can hold passwords. Use `auth_env` to keep them out of it, and keep it private
  (`chmod 600`). The client warns once, on Unix, when group or others can read it, but it still
  runs.
- Not yet in the file: a per-hop `proxy` (reached through the previous hop), and per-hop client
  keys, which will come with the identity extension ([decision 0006](decisions/0006-client-key-identity.md)).

### Tests

`conformance/ext/chain_test.go` covers each pattern above in one command:

- two and three hops, over TCP and UDP;
- an HTTP proxy before hop 1;
- a reverse SOCKS remote at the last hop;
- per-hop auth and fingerprints from a chain file;
- a wrong fingerprint, and a denied next hop, both reported under their hop;
- a middle hop restarting;
- the `--extended` gate.

They run with Go servers (rust-go) and chisel-rs servers (rust-rust), in the extension lane
(`make ratchet-ext`).
