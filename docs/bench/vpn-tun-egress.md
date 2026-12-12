# TUN VPN: the stack sends its whole window each turn (crs-hpvf, 2026-12-12)

Why `vpn-tun` (stream mode) downloaded at about a third of its upload on the `lan` profile, and
the fix. It follows [vpn-tun-download-profile.md](vpn-tun-download-profile.md) (crs-74xw), which
found the download paced by acknowledgements from the app, and
[vpn-tun-offload.md](vpn-tun-offload.md) (crs-obsp).

**Result.** Download went from a median of 773 to 3119 Mbit/s on the laptop, level with upload,
and on a GitHub runner to 2787 Mbit/s, above kernel WireGuard's 2061 in the same run.

## The limiter

smoltcp 0.12's `Interface::poll` runs egress once, and egress dispatches each socket once; a TCP
socket's dispatch emits at most one segment. The engine called `poll` twice per turn, and a turn
ran about once per packet from the device, which in download is the app's acknowledgement. So the
stack sent about two segments per acknowledgement, whatever the window and the socket held: the
crs-74xw trace saw about 47 000 data packets a second against about 21 000 acknowledgements,
roughly one engine turn each. Bigger socket buffers and reading ahead could not help, and offloaded
frames only helped by making each segment bigger (jumbo MTU).

Upload never had the limit: ingress takes every queued packet in one `poll`, and the stack only
acknowledges what it received.

## The fix

A turn of the engine is now ingress, service, then send: `poll_egress` round after round until
a round sends nothing or the device queue is full (at most 64 rounds, so a turn always ends). The
device queue's backpressure (crs-74xw) still holds the stack back when the TUN writer lags.
Pinned by `vpn::engine::tests::one_turn_sends_the_whole_window`: one turn sent 2920 of the 65536
bytes the window allowed before, all but a Nagle-held tail after.

## Method

A laptop (not a CI runner) shared with other builds, the Bench-VPN harness
(`scripts/vpn_bench.py`) in its own user and network namespace, the `lan` profile (no netem), 5 s
of bulk data each way, release builds of `dev` (base) and of this branch, rounds alternating
between the two. Kernel WireGuard and the reference VPNs could not run in the namespace (no `wg`
on the laptop); the Bench-VPN workflow has them.

| Build | Download Mbit/s (5 rounds) | median | Upload Mbit/s (5 rounds) | median |
|---|---|---:|---|---:|
| base (`dev`) | 180, 891, 513, 837, 773 | **773** | 2494, 2655, 1419, 2610, 2471 | **2494** |
| this branch | 3256, 3119, 2033, 3084, 3191 | **3119** | 2607, 1812, 2201, 2579, 2240 | **2240** |

The base's first round and the third round of each ran while other builds loaded the laptop.
Upload's difference is within the run-to-run noise. One round of the jumbo row
(`vpn-tun +jumbo`, offloaded, MTU 9000) on this branch measured 4755 down and 3904 up, against
5159 and 4619 (medians) in crs-obsp's runs: the fix matters at the default MTU, where segments
are small and many.

## GitHub-hosted runner (2026-12-12)

The Bench-VPN job (`nightly.yml`, job `vpn-bench`, profile `lan`, 5 s each way) on this branch,
run 49009663003, recorded with `scripts/bench-record --history-only` in
[history/2026-12-12-49009663003.md](history/2026-12-12-49009663003.md) (a branch run, so not the
latest numbers in `vpn-compare.md`). Kernel WireGuard ran in the same job, on the same runner.

| Row | Download Mbit/s | Upload Mbit/s |
|---|---:|---:|
| `chisel-rs vpn-tun` | **2787** | 2197 |
| `vpn-tun +offload` | 3829 | 2652 |
| `vpn-tun +jumbo` | 4003 | 4515 |
| kernel WireGuard | 2061 | 2057 |

This runner was slower than the one in the v0.4.1 run (kernel WireGuard 2061 here against 4238
there), so compare rows within the run. Within it, `vpn-tun` download is 1.35x kernel WireGuard's,
not 2x slower than it, which meets the bead's acceptance. In the v0.4.1 run the same row was 0.31x (1307
against 4238). Offloaded frames now help download too (+37%): with the stack no longer held to two
segments a turn, fewer and larger writes to the TUN pay off.
