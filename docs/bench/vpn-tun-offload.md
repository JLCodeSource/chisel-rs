# TUN VPN: offloaded frames and a larger MTU (crs-obsp, 2026-12-12)

What batched, offloaded TUN I/O (`IFF_VNET_HDR`, TSO) and a larger device MTU do for the
`vpn-tun` row of Bench-VPN on the `lan` profile. It follows
[vpn-tun-download-profile.md](vpn-tun-download-profile.md) (crs-74xw), which found the download
paced by the per-packet round trip through the TUN, not by CPU.

**Result.** The device's MTU is the lever: with the TUN at 9000 the stack's TCP carries 8960-byte
segments, so the same bytes cross the engine, the queues and the TUN in about a sixth of the
packets, and download goes from about 0.95 to about 5.2 Gbit/s. Offloaded frames alone (the MTU left
at 1400) add about 15% on the laptop and nothing measurable for download on the GitHub runners
(see the runner table), because each frame carries up to 64 KiB but the stack still builds and
parses 1360-byte segments. Both are off unless the launcher asks (see below).

## Method

A laptop (not a CI runner), the Bench-VPN harness (`scripts/vpn_bench.py`) in its own user and
network namespace, the `lan` profile (no netem), 5 s of bulk data each way per row, a release
build of this branch. Five rounds, each measuring the three rows one after the other. Single
rounds swing by about ±10%; the medians are what to compare.

| Row | Device | Download Mbit/s (5 rounds) | median | Upload Mbit/s (5 rounds) | median |
|---|---|---|---:|---|---:|
| `vpn-tun` | plain, MTU 1400 | 930, 952, 1031, 1023, 944 | **952** | 2956, 2994, 3131, 3057, 2847 | **2994** |
| `vpn-tun +offload` | `IFF_VNET_HDR`, MTU 1400 | 1116, 1142, 1086, 1139, 1080 | **1116** | 3100, 3105, 3342, 2974, 3146 | **3105** |
| `vpn-tun +jumbo` | `IFF_VNET_HDR`, MTU 9000 | 5159, 5353, 5360, 4955, 4856 | **5159** | 4619, 4825, 4371, 4268, 4900 | **4619** |

Host CPU seconds over the run rose from about 54 to about 68 with the jumbo row, as it moves five
times the bytes. One round of an earlier build (the stack's MTU forced by an environment variable)
measured the **plain** device at MTU 9000 at 5368 down and 4843 up, and offloaded at 5209 and 4825,
and at MTU 65000 plain 3751 and 5800, offloaded 3586 and 5253: past the TUN's usual jumbo size the
segments no longer help, and offload adds nothing once the MTU is large. The numbers on a
GitHub-hosted runner differ (4 vCPU, shared); run the Bench-VPN workflow for the rows
`chisel-rs vpn-tun`, `+offload` and `+jumbo`.

## GitHub-hosted runners (2026-12-12)

The Bench-VPN job (`nightly.yml`, job `vpn-bench`, profile `lan`, 5 s each way) dispatched three
times on this branch, `ubuntu-24.04` runners (4 vCPU, shared); all three runs succeeded (runs
48939466238, 48939472951 and 48939479524). The laptop's plain row (952) and the earlier runner
profile's (about 1200) are not comparable with each other; compare rows within a column.

| Row | Download Mbit/s (3 runs) | median | Upload Mbit/s (3 runs) | median |
|---|---|---:|---|---:|
| `vpn-tun` (plain, MTU 1400) | 529, 774, 737 | **737** | 1586, 2590, 2389 | **2389** |
| `+offload` (MTU 1400) | 518, 667, 671 | **667** | 1891, 2872, 2705 | **2705** |
| `+jumbo` (offload, MTU 9000) | 2729, 3960, 3608 | **3608** | 3246, 5247, 4759 | **4759** |

On the runners the MTU is again the lever (about 5x download, 2x upload), while offload alone
does not move download beyond the run-to-run noise (about +13% upload). Runner numbers are lower
than the laptop's: the runner has 4 shared vCPUs for the client, server and peer.

## What was built

- `Tun::open_offloaded(name)` and a descriptor passed down with `IFF_VNET_HDR` set
  (`--vpn-tun-fd`, from the launcher) turn the device's frames into a 10-byte `virtio_net_hdr`
  and a packet of up to 64 KiB. The client asks for `TUN_F_CSUM | TUN_F_TSO4 | TUN_F_TSO6`.
- Read: a large TCP frame is split into its segments (complete checksums) so the engine is
  unchanged. Write: the stack's packets (up to 64 per batch) are merged, one flow's contiguous data
  segments to a frame, and written with one syscall each.
- `Tun::into_device` tells the engine the TUN's MTU, and the stack's TCP uses it (576 to 65535)
  instead of a fixed 1500.

## Not done, and why

- **Multi-queue** (`IFF_MULTI_QUEUE`) is not built. The profile shows one flow paced by the hops
  per packet; a second queue helps many flows on many cores, not this, and it changes how the
  helper and `--vpn-tun-fd` hand over descriptors (one per queue). A bead, if wanted.
- **The TUN helper** (`chisel-tun-helper`'s `open-tun`) still opens without `IFF_VNET_HDR`; the
  launcher or `Tun::open_offloaded` is the way to offload today.
- **No flag** in the CLI: the launcher decides by how it opens the descriptor, so a plain device
  behaves exactly as before.
