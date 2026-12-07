# Benchmarking chisel against VPNs

`scripts/vpn_bench.py` compares the chisel modes with popular VPNs on one emulated link. The
[Bench-VPN workflow](../.github/workflows/vpn-bench.yml) runs it on a GitHub-hosted runner, by hand
and weekly (never on pull requests), and the result table is in
[bench/vpn-compare.md](bench/vpn-compare.md). The Rust and Go chisel to chisel comparison is the
other benchmark, [perf.md](perf.md).

## The link

A client and a server network namespace are joined by a veth pair, with `tc netem` on both ends.
Delays and rates apply to each direction, so the round trip is twice the delay.

| Profile | Each way |
|---|---|
| `lan` | nothing added |
| `wan` | 20 ms, 100 Mbit/s |
| `lossy` | 20 ms, 1% loss, 100 Mbit/s |

## The contenders

| Contender | How it reaches the peer |
|---|---|
| chisel-rs ws | a forwarded port (`127.0.0.1:7001:peer:7000`) |
| chisel-rs socks | a SOCKS remote (`127.0.0.1:1080:socks`) |
| chisel-rs vpn-socks | VPN userspace mode (`--extended --vpn --identities` on the server, `--identity --vpn-socks` on the client) |
| go chisel ws, go chisel socks | the same two, with the Go reference |
| wireguard (kernel) | a routed address, `wg0` in each namespace |
| openvpn udp, openvpn tcp | a routed address, a point-to-point tun, TLS with self-signed certificates, no data-channel offload |
| ssh socks | `ssh -D`, against an `sshd` in the server namespace |

The peer is one small server behind the tunnel; every contender is measured by the same code, so
only the tunnel differs. The extension domain and every key are made up for each run.

## What is measured

| Metric | Better | How |
|---|---|---|
| connect ms | ↓ lower | from starting the tunnel's client side to the first answer through it |
| latency median, p95, jitter ms | ↓ lower | a 1-byte ping-pong over one connection; jitter is the mean change between consecutive samples |
| download, upload Mbit/s | ↑ higher | one connection, bulk data for a fixed time (5 s by default) |
| host CPU s | ↓ lower | the whole host's busy time while the throughput ran; the only figure a kernel tunnel has |
| tunnel RSS MB | ↓ lower | peak resident memory of the tunnel's processes; n/a for kernel WireGuard |

Loss shows the TCP-over-TCP penalty: a tunnel that carries TCP over a TCP connection (chisel,
OpenVPN over TCP, ssh) retransmits twice, and the `lossy` rows show what it costs.
A contender that cannot run on the runner (a missing binary, a tunnel that does not come up) is a
row that says why; the others are still measured.

## Running it

In CI, run the **Bench-VPN** workflow. Locally, with the binaries built (`<target dir>` is cargo's: `target`, or `CARGO_TARGET_DIR`):

```sh
scripts/vpn_bench.py run --chisel-rs <target dir>/release/chisel --chisel-go /path/to/chisel-go \
    --profiles lan,wan --duration 5 --json vpn.json --md vpn.md
```

As root, it uses real namespaces. Without root it re-runs itself in a user and network namespace of
its own (`unshare -Urnm`), where the chisel contenders and OpenVPN work, and WireGuard and `sshd`
need a runner that allows them. `--only "chisel-rs ws,openvpn udp"` runs a few. To put a run's
results in the doc: `scripts/vpn_bench.py doc --json vpn.json --doc docs/bench/vpn-compare.md`.

Numbers from a laptop are for trying the harness, not for comparing: the host CPU column in
particular counts everything the machine is doing. Use a runner.

## Not covered yet

Userspace WireGuard (boringtun), `ssh -w`, Tailscale and IPsec (strongSwan) are follow-on
contenders, as is chisel's QUIC path (crs-10g.10) once it exists.
