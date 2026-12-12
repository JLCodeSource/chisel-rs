# L3 packet mode: first benchmark (crs-2oa0, 2026-12-12)

The first numbers for [decision 0019](../decisions/0019-l3-packet-mode.md)'s L3 mode after slice L3
(IPv6 packets over a QUIC datagram lane, routing only), beside stream mode's `vpn-tun` rows.

**Only the `lan` profile has been run.** The `wan` (100 Mbit, 20 ms) and `lossy` (1%) profiles of
0019 §10 **have not been run yet**: that run needs the maintainer's approval, which had not been
given when this was written. Nothing here says how L3 behaves with latency or loss.

**Result.** L3 **misses 0019's target** for this slice (`lan` at least 2x stream mode). Download is
about 1.6x stream mode, upload is slower than stream mode (about 0.6x, 0.7x with offload), and
connecting takes about half a second against 90 ms. The slice ships anyway, as 0019 §10 says: the
mode is off by default, and a missed floor files a tuning bead. The causes have not been looked into.

## Method

A laptop (not a CI runner, 20 logical CPUs, Linux 7.0), the Bench-VPN harness
(`scripts/vpn_bench.py`) in its own user and network namespaces, the `lan` profile (no netem), 5 s
of bulk data each way per row, a release build of the branch. **One round**, so read ratios, not
digits: single rounds of this harness swing by about ±10%. The rows were measured before the
branch's last two refactors, which change no packet handling on the path measured.

The L3 rows use a TUN at **each** end (the server's through `--vpn-tun-fd`) and IPv6 inside; the
`vpn-tun` rows use a TUN on the client only and IPv4 inside, so the two differ by more than the
transport. There is no WireGuard or Tailscale reference in this run.

## `lan`

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs vpn-tun | 90.7 | 0.1 | 0.2 | 0.0 | 1038.6 | 2615.7 | 71.5 | 46.8 |
| chisel-rs vpn-tun +offload | 290.7 | 0.2 | 0.3 | 0.0 | 822.2 | 2542.7 | 76.0 | 46.7 |
| chisel-rs vpn-l3 | 508.3 | 0.1 | 0.2 | 0.0 | 1668.3 | 1510.7 | 96.8 | 46.4 |
| chisel-rs vpn-l3 +offload | 538.8 | 0.2 | 0.3 | 0.0 | 1515.1 | 1859.8 | 102.3 | 46.7 |

Host CPU seconds are for the whole machine over the row, the traffic generator included.

The server's own count for the bulk rows was 2 packets dropped of about 1.9 million (plain) and 16
of about 1.7 million (offload).

## Rerun

```bash
python3 scripts/vpn_bench.py run --chisel-rs <release chisel> --chisel-go <go chisel> \
  --only "chisel-rs vpn-l3,chisel-rs vpn-l3 +offload,chisel-rs vpn-tun,chisel-rs vpn-tun +offload" \
  --profiles lan,wan,lossy --duration 5 --md <out>.md
```
