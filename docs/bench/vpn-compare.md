# chisel against popular VPNs

How the chisel modes compare with WireGuard, OpenVPN, Tailscale and ssh on an emulated link. Method, contenders
and how to rerun it are in [docs/vpn-bench.md](../vpn-bench.md); the numbers below are spliced in from a
Bench-VPN run.

## What each contender is

Read the rows by what they are, not by their names. The row ids are kept as they are so that the
[history](history/) files line up.

- **`vpn-tun` is the VPN.** A real TUN device with an address, routes and ICMP, for every program on
  the machine. It is the like-for-like comparison with **WireGuard (kernel)** and **Tailscale
  kernel**, which are interfaces too.
- **`vpn-socks` is not a VPN.** It is a SOCKS5 proxy whose connections are routed over the mesh by a
  userspace TCP/IP stack: no interface, no ICMP, and only the programs pointed at the proxy use it.
  It matches **Tailscale userspace**, which is also a userspace stack with a SOCKS5 server, and is
  not comparable with WireGuard.
- **`ws` and `socks`** are plain chisel: a forwarded port, and a SOCKS5 remote on the server. **`quic`**
  carries the same two over QUIC. They are tunnels for particular connections, like `ssh -D`.
- **WireGuard (kernel)** and **OpenVPN** are interfaces; **ssh socks** is a SOCKS5 proxy over one
  SSH connection.
- **`+ext`, `+require-pq` and `+classical`** are a chisel-rs row with only its key exchange changed
  (see [vpn-bench.md](../vpn-bench.md)).

<!-- VPNBENCH:START -->
Run [48846666983](https://github.com/chisel-rs/chisel-rs/actions/runs/48846666983) of the Nightly workflow, 2026-12-11, from `bead/crs-t1s2`, measuring commit `66259cff21b1`, on a GitHub-hosted runner. A shared runner is noisy: read the ratios, not the digits.

### lan

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 52.8 | 0.1 | 0.1 | 0.0 | 11354.0 | 9319.7 | 25.8 | 51.0 |
| chisel-rs ws +ext | 51.7 | 0.1 | 0.1 | 0.0 | 11172.1 | 9846.8 | 25.1 | 53.0 |
| chisel-rs ws +require-pq | 51.7 | 0.1 | 0.1 | 0.0 | 10871.0 | 9950.9 | 25.4 | 51.7 |
| chisel-rs ws +classical | 49.5 | 0.1 | 0.1 | 0.0 | 11173.3 | 9632.0 | 25.8 | 50.6 |
| chisel-rs socks | 50.6 | 0.1 | 0.1 | 0.0 | 10298.8 | 9893.2 | 24.7 | 50.6 |
| chisel-rs socks +ext | 50.0 | 0.1 | 0.1 | 0.0 | 12036.8 | 10013.2 | 26.0 | 52.4 |
| chisel-rs socks +require-pq | 50.2 | 0.1 | 0.1 | 0.0 | 11842.6 | 10190.9 | 25.7 | 54.3 |
| chisel-rs socks +classical | 49.4 | 0.0 | 0.1 | 0.0 | 11209.5 | 9901.9 | 25.6 | 51.3 |
| chisel-rs vpn-socks | 50.5 | 0.1 | 0.1 | 0.0 | 11541.9 | 9343.7 | 27.6 | 53.4 |
| chisel-rs vpn-socks +require-pq | 50.0 | 0.1 | 0.1 | 0.0 | 12209.0 | 9752.9 | 27.8 | 56.3 |
| chisel-rs vpn-socks +classical | 50.4 | 0.1 | 0.1 | 0.0 | 12038.8 | 9876.2 | 27.9 | 52.6 |
| chisel-rs quic ws | 30.9 | 0.1 | 0.1 | 0.0 | 5595.3 | 5419.1 | 26.0 | 48.0 |
| chisel-rs quic ws +require-pq | 31.1 | 0.1 | 0.1 | 0.0 | 5396.2 | 5466.8 | 26.2 | 46.9 |
| chisel-rs quic ws +classical | 31.0 | 0.1 | 0.1 | 0.0 | 5379.6 | 5299.0 | 25.6 | 46.4 |
| chisel-rs quic socks | 30.9 | 0.1 | 0.1 | 0.0 | 5301.7 | 5443.8 | 25.6 | 47.5 |
| chisel-rs quic socks +require-pq | 31.0 | 0.1 | 0.1 | 0.0 | 5151.0 | 5421.0 | 25.0 | 47.7 |
| chisel-rs quic socks +classical | 30.9 | 0.1 | 0.1 | 0.0 | 5451.1 | 5467.5 | 25.4 | 47.7 |
| chisel-rs vpn-tun | 62.3 | 0.1 | 0.2 | 0.0 | 1306.7 | 3192.8 | 23.4 | 45.0 |
| chisel-rs vpn-tun +require-pq | 57.1 | 0.1 | 0.2 | 0.0 | 1310.6 | 3148.3 | 23.5 | 45.5 |
| chisel-rs vpn-tun +classical | 58.0 | 0.1 | 0.2 | 0.0 | 1304.1 | 3196.0 | 23.5 | 45.9 |
| go chisel ws | 50.4 | 0.1 | 0.1 | 0.0 | 5282.9 | 4809.8 | 27.1 | 41.0 |
| go chisel socks | 50.4 | 0.1 | 0.1 | 0.0 | 5255.4 | 4713.6 | 27.1 | 40.9 |
| wireguard (kernel) | 49.2 | 0.1 | 0.1 | 0.0 | 4237.9 | 4366.3 | 32.6 | n/a |
| openvpn udp | 934.3 | 0.1 | 0.1 | 0.0 | 1322.4 | 1302.1 | 22.8 | 19.8 |
| openvpn tcp | 1235.3 | 0.1 | 0.1 | 0.4 | 1150.1 | 1141.3 | 21.9 | 19.9 |
| ssh socks | 450.3 | 0.1 | 0.1 | 0.0 | 6889.0 | 6090.2 | 22.6 | 20.3 |
| tailscale userspace | 4012.7 | 0.2 | 0.2 | 0.0 | 4215.5 | 4324.7 | 35.2 | 167.8 |
| tailscale userspace derp | 5754.7 | 0.3 | 0.3 | 0.0 | 463.6 | 494.3 | 30.3 | 148.7 |
| tailscale kernel | 3368.4 | 0.1 | 0.2 | 0.0 | 6434.1 | 6410.3 | 36.0 | 171.4 |
| tailscale kernel derp | 6119.6 | 0.2 | 0.2 | 0.0 | 533.4 | 546.2 | 29.7 | 169.0 |

Post-quantum against classical (handshake: median of fresh client starts; throughput: steady state):

| Mode | classical kex | classical handshake ms | classical download Mbit/s | classical upload Mbit/s | hybrid kex | hybrid handshake ms | hybrid download Mbit/s | hybrid upload Mbit/s | require-pq kex | require-pq handshake ms | require-pq download Mbit/s | require-pq upload Mbit/s |
|---|---|---:|---:|---:|---|---:|---:|---:|---|---:|---:|---:|
| ws | curve25519-sha256 | 5.7 | 11173.3 | 9632.0 | mlkem768x25519-sha256 | 5.7 | 11172.1 | 9846.8 | mlkem768x25519-sha256 | 5.7 | 10871.0 | 9950.9 |
| socks | curve25519-sha256 | 5.8 | 11209.5 | 9901.9 | mlkem768x25519-sha256 | 5.8 | 12036.8 | 10013.2 | mlkem768x25519-sha256 | 5.9 | 11842.6 | 10190.9 |
| vpn-socks | curve25519-sha256 | 5.8 | 12038.8 | 9876.2 | mlkem768x25519-sha256 | 5.8 | 11541.9 | 9343.7 | mlkem768x25519-sha256 | 5.8 | 12209.0 | 9752.9 |
| quic ws | curve25519-sha256 | 32.2 | 5379.6 | 5299.0 | mlkem768x25519-sha256 | 32.1 | 5595.3 | 5419.1 | mlkem768x25519-sha256 | 32.4 | 5396.2 | 5466.8 |
| quic socks | curve25519-sha256 | 27.7 | 5451.1 | 5467.5 | mlkem768x25519-sha256 | 27.6 | 5301.7 | 5443.8 | mlkem768x25519-sha256 | 28.2 | 5151.0 | 5421.0 |
| vpn-tun | curve25519-sha256 | 51.2 | 1304.1 | 3196.0 | mlkem768x25519-sha256 | 51.2 | 1306.7 | 3192.8 | mlkem768x25519-sha256 | 51.2 | 1310.6 | 3148.3 |

### wan (delay 20ms rate 100mbit each way)

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 410.8 | 40.8 | 41.2 | 0.2 | 93.3 | 93.1 | 1.1 | 37.8 |
| chisel-rs ws +ext | 370.8 | 40.6 | 41.0 | 0.1 | 93.2 | 93.1 | 1.0 | 38.4 |
| chisel-rs ws +require-pq | 369.4 | 40.7 | 41.1 | 0.2 | 93.2 | 93.1 | 1.0 | 38.7 |
| chisel-rs ws +classical | 370.3 | 40.8 | 41.1 | 0.2 | 93.1 | 93.2 | 1.0 | 38.3 |
| chisel-rs socks | 451.9 | 40.8 | 41.1 | 0.1 | 93.2 | 93.2 | 1.0 | 38.5 |
| chisel-rs socks +ext | 452.2 | 40.7 | 41.1 | 0.1 | 93.2 | 93.0 | 1.0 | 38.1 |
| chisel-rs socks +require-pq | 450.0 | 40.8 | 41.1 | 0.2 | 93.2 | 93.2 | 1.0 | 38.7 |
| chisel-rs socks +classical | 452.0 | 40.7 | 40.9 | 0.1 | 93.2 | 93.2 | 1.1 | 38.1 |
| chisel-rs vpn-socks | 531.9 | 40.5 | 40.9 | 0.1 | 93.2 | 93.1 | 1.0 | 40.5 |
| chisel-rs vpn-socks +require-pq | 531.9 | 40.6 | 40.9 | 0.1 | 93.2 | 93.1 | 1.0 | 41.2 |
| chisel-rs vpn-socks +classical | 533.7 | 40.8 | 41.0 | 0.2 | 93.2 | 93.1 | 1.0 | 39.9 |
| chisel-rs quic ws | 438.2 | 40.6 | 41.1 | 0.2 | 91.3 | 90.7 | 1.4 | 46.4 |
| chisel-rs quic ws +require-pq | 438.2 | 40.6 | 40.9 | 0.2 | 91.2 | 90.8 | 1.4 | 46.4 |
| chisel-rs quic ws +classical | 438.6 | 40.6 | 41.0 | 0.2 | 91.4 | 90.8 | 1.4 | 45.7 |
| chisel-rs quic socks | 438.1 | 40.6 | 40.9 | 0.1 | 91.3 | 90.9 | 1.4 | 46.9 |
| chisel-rs quic socks +require-pq | 437.7 | 40.6 | 41.0 | 0.1 | 91.2 | 90.9 | 1.4 | 45.6 |
| chisel-rs quic socks +classical | 438.2 | 40.6 | 40.9 | 0.1 | 91.3 | 91.0 | 1.4 | 46.4 |
| chisel-rs vpn-tun | 737.5 | 40.8 | 41.0 | 0.2 | 93.2 | 91.5 | 2.0 | 40.1 |
| chisel-rs vpn-tun +require-pq | 741.0 | 40.7 | 41.0 | 0.1 | 93.2 | 91.5 | 2.0 | 38.7 |
| chisel-rs vpn-tun +classical | 736.3 | 40.7 | 41.0 | 0.2 | 93.3 | 91.5 | 2.3 | 40.2 |
| go chisel ws | 410.9 | 40.5 | 40.8 | 0.1 | 93.0 | 64.7 | 1.3 | 37.8 |
| go chisel socks | 491.5 | 40.6 | 40.9 | 0.1 | 93.1 | 65.6 | 1.5 | 37.9 |
| wireguard (kernel) | 171.6 | 40.6 | 41.1 | 0.3 | 88.6 | 88.6 | 4.3 | n/a |
| openvpn udp | 1635.0 | 40.6 | 40.9 | 0.1 | 89.2 | 89.0 | 4.1 | 20.0 |
| openvpn tcp | 1795.3 | 40.7 | 41.2 | 4.3 | 53.4 | 48.7 | 2.5 | 19.9 |
| ssh socks | 733.1 | 40.6 | 40.9 | 0.1 | 93.3 | 64.9 | 1.2 | 19.6 |
| tailscale userspace | 3687.4 | 40.7 | 40.8 | 0.1 | 86.3 | 85.0 | 8.2 | 142.9 |
| tailscale userspace derp | 6559.7 | 40.7 | 40.9 | 0.1 | 80.3 | 66.4 | 18.9 | 142.8 |
| tailscale kernel | 3563.5 | 40.7 | 40.9 | 0.2 | 87.6 | 87.5 | 2.7 | 139.6 |
| tailscale kernel derp | 6428.7 | 40.9 | 41.2 | 0.2 | 80.8 | 82.1 | 10.0 | 162.5 |

Post-quantum against classical (handshake: median of fresh client starts; throughput: steady state):

| Mode | classical kex | classical handshake ms | classical download Mbit/s | classical upload Mbit/s | hybrid kex | hybrid handshake ms | hybrid download Mbit/s | hybrid upload Mbit/s | require-pq kex | require-pq handshake ms | require-pq download Mbit/s | require-pq upload Mbit/s |
|---|---|---:|---:|---:|---|---:|---:|---:|---|---:|---:|---:|
| ws | curve25519-sha256 | 368.3 | 93.1 | 93.2 | mlkem768x25519-sha256 | 368.6 | 93.2 | 93.1 | mlkem768x25519-sha256 | 368.2 | 93.2 | 93.1 |
| socks | curve25519-sha256 | 448.9 | 93.2 | 93.2 | mlkem768x25519-sha256 | 449.6 | 93.2 | 93.0 | mlkem768x25519-sha256 | 449.2 | 93.2 | 93.2 |
| vpn-socks | curve25519-sha256 | 450.7 | 93.2 | 93.1 | mlkem768x25519-sha256 | 451.3 | 93.2 | 93.1 | mlkem768x25519-sha256 | 452.2 | 93.2 | 93.1 |
| quic ws | curve25519-sha256 | 433.8 | 91.4 | 90.8 | mlkem768x25519-sha256 | 434.6 | 91.3 | 90.7 | mlkem768x25519-sha256 | 434.4 | 91.2 | 90.8 |
| quic socks | curve25519-sha256 | 449.1 | 91.3 | 91.0 | mlkem768x25519-sha256 | 448.3 | 91.3 | 90.9 | mlkem768x25519-sha256 | 449.3 | 91.2 | 90.9 |
| vpn-tun | curve25519-sha256 | 537.5 | 93.3 | 91.5 | mlkem768x25519-sha256 | 538.7 | 93.2 | 91.5 | mlkem768x25519-sha256 | 537.0 | 93.2 | 91.5 |

### lossy (delay 20ms loss 1% rate 100mbit each way)

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 410.4 | 40.5 | 40.6 | 0.1 | 5.6 | 4.4 | 0.8 | 36.5 |
| chisel-rs ws +ext | 370.4 | 40.6 | 40.8 | 10.0 | 4.0 | 4.2 | 0.8 | 37.1 |
| chisel-rs ws +require-pq | 614.5 | 40.7 | 41.1 | 10.1 | 3.8 | 3.2 | 0.9 | 36.5 |
| chisel-rs ws +classical | 370.6 | 40.7 | 41.1 | 20.0 | 4.5 | 4.3 | 0.9 | 37.9 |
| chisel-rs socks | 451.6 | 40.8 | 41.0 | 25.3 | 4.8 | 4.2 | 0.9 | 37.2 |
| chisel-rs socks +ext | 451.1 | 40.7 | 41.0 | 0.2 | 4.8 | 10.9 | 0.9 | 38.4 |
| chisel-rs socks +require-pq | 452.0 | 40.9 | 41.2 | 5.1 | 4.2 | 7.7 | 1.0 | 37.6 |
| chisel-rs socks +classical | 452.0 | 40.7 | 40.9 | 5.0 | 9.5 | 4.3 | 0.9 | 38.2 |
| chisel-rs vpn-socks | 734.7 | 40.8 | 41.2 | 10.2 | 4.2 | 3.5 | 0.9 | 38.3 |
| chisel-rs vpn-socks +require-pq | 533.4 | 40.8 | 41.1 | 5.1 | 4.9 | 6.0 | 1.0 | 39.2 |
| chisel-rs vpn-socks +classical | 534.1 | 40.9 | 41.2 | 5.1 | 4.8 | 4.4 | 1.0 | 39.2 |
| chisel-rs quic ws | 930.8 | 40.9 | 41.2 | 2.4 | 17.7 | 10.8 | 1.1 | 45.8 |
| chisel-rs quic ws +require-pq | 1485.1 | 40.8 | 41.2 | 4.5 | 16.8 | 8.4 | 1.2 | 45.4 |
| chisel-rs quic ws +classical | 1483.7 | 40.8 | 41.4 | 8.9 | 8.1 | 8.2 | 1.2 | 44.0 |
| chisel-rs quic socks | 441.4 | 40.8 | 41.1 | 2.3 | 13.6 | 6.2 | 1.1 | 44.6 |
| chisel-rs quic socks +require-pq | 438.3 | 40.8 | 41.2 | 11.5 | 7.2 | 12.6 | 1.2 | 43.3 |
| chisel-rs quic socks +classical | 1477.0 | 41.0 | 41.3 | 2.4 | 6.4 | 6.7 | 1.1 | 43.8 |
| chisel-rs vpn-tun | 734.4 | 41.0 | 283.1 | 28.5 | 3.7 | 3.5 | 1.0 | 39.0 |
| chisel-rs vpn-tun +require-pq | 741.5 | 40.9 | 41.5 | 17.5 | 3.9 | 4.0 | 1.1 | 38.1 |
| chisel-rs vpn-tun +classical | 737.7 | 40.9 | 41.2 | 5.1 | 5.4 | 3.9 | 1.1 | 38.7 |
| go chisel ws | 465.2 | 40.7 | 41.0 | 10.0 | 4.3 | 6.3 | 1.0 | 37.6 |
| go chisel socks | 493.7 | 40.7 | 41.0 | 15.4 | 3.6 | 3.8 | 0.8 | 37.7 |
| wireguard (kernel) | 171.0 | 40.7 | 41.0 | 5.2 | 3.5 | 5.5 | 0.7 | n/a |
| openvpn udp | 1035.5 | 40.7 | 284.3 | 26.2 | 2.5 | 3.6 | 0.7 | 20.0 |
| openvpn tcp | 1797.0 | 40.6 | 121.8 | 20.1 | 3.5 | 4.9 | 0.7 | 20.0 |
| ssh socks | 732.2 | 40.6 | 40.9 | 0.1 | 7.3 | 4.6 | 1.1 | 19.7 |
| tailscale userspace | 3687.6 | 40.7 | 40.9 | 4.2 | 4.0 | 7.1 | 2.0 | 137.8 |
| tailscale userspace derp | 7562.3 | 40.8 | 93.7 | 15.9 | 3.9 | 3.4 | 2.7 | 138.9 |
| tailscale kernel | 3552.4 | 40.8 | 41.4 | 25.0 | 4.1 | 8.0 | 1.5 | 138.7 |
| tailscale kernel derp | 6416.3 | 41.0 | 41.3 | 10.8 | 4.6 | 3.7 | 1.4 | 143.0 |

Post-quantum against classical (handshake: median of fresh client starts; throughput: steady state):

| Mode | classical kex | classical handshake ms | classical download Mbit/s | classical upload Mbit/s | hybrid kex | hybrid handshake ms | hybrid download Mbit/s | hybrid upload Mbit/s | require-pq kex | require-pq handshake ms | require-pq download Mbit/s | require-pq upload Mbit/s |
|---|---|---:|---:|---:|---|---:|---:|---:|---|---:|---:|---:|
| ws | curve25519-sha256 | 368.1 | 4.5 | 4.3 | mlkem768x25519-sha256 | 367.8 | 4.0 | 4.2 | mlkem768x25519-sha256 | 369.0 | 3.8 | 3.2 |
| socks | curve25519-sha256 | 448.9 | 9.5 | 4.3 | mlkem768x25519-sha256 | 450.5 | 4.8 | 10.9 | mlkem768x25519-sha256 | 450.1 | 4.2 | 7.7 |
| vpn-socks | curve25519-sha256 | 448.8 | 4.8 | 4.4 | mlkem768x25519-sha256 | 449.9 | 4.2 | 3.5 | mlkem768x25519-sha256 | 448.9 | 4.9 | 6.0 |
| quic ws | curve25519-sha256 | 435.7 | 8.1 | 8.2 | mlkem768x25519-sha256 | 436.1 | 17.7 | 10.8 | mlkem768x25519-sha256 | 435.2 | 16.8 | 8.4 |
| quic socks | curve25519-sha256 | 450.6 | 6.4 | 6.7 | mlkem768x25519-sha256 | 450.3 | 13.6 | 6.2 | mlkem768x25519-sha256 | 451.2 | 7.2 | 12.6 |
| vpn-tun | curve25519-sha256 | 539.8 | 5.4 | 3.9 | mlkem768x25519-sha256 | 539.7 | 3.7 | 3.5 | mlkem768x25519-sha256 | 541.2 | 3.9 | 4.0 |

<!-- VPNBENCH:END -->

## What the numbers say (crs-t1s2)

Read from the run above (v0.4.1, `66259cff`, one run per profile on a shared runner) and the same
harness on v0.4.0 (`2fbc9b7e`, [run 48846661364](bench/history/2026-12-11-48846661364.md)). Single
5 s measurements: the `lan` and `wan` rows repeat to a few percent between the two runs, the
`lossy` rows do not (the same contender varies two to three times), so no `lossy` ranking below is a
finding.

**Post-quantum costs nothing you can measure.** chisel-rs negotiates the hybrid ML-KEM exchange by
default, so `--require-pq` changes no behaviour on a chisel-rs to chisel-rs link (its kex column
is `mlkem768x25519-sha256` either way), and the classical build, which negotiates
`curve25519-sha256`, and `--require-pq` differ from it by at most 1.6 ms of handshake on `wan` (368.1 against 367.8 ms
for a forwarded port, 448.9 against 450.5 ms for SOCKS, and the same within a millisecond for QUIC and
the TUN) and by nothing in steady-state throughput. The handshake is the whole cost, and it is
smaller than the run-to-run spread. The server's key exchange work is measured on its own in
[perf.md](../perf.md) (about 0.1 ms).

**QUIC.** On `wan` it matches the websocket path (91.3 against 93.2 Mbit/s) at a connect time
of 438 ms against 371 to 411 ms. On `lan` it carries 5.6 Gbit/s where the websocket path carries
11.4 Gbit/s, for the same CPU: UDP and QUIC's per-packet work, not the link, is the limit there. On
`lossy` it was ahead of the websocket path in both runs (17.7 and 13.6 Mbit/s against 4 to 5.6 on v0.4.1,
6.8 against 3.9 on v0.4.0), which is what it is for, but a single 5 s run cannot size the gain.

**Tailscale.** Its kernel mode on `lan` (6.4 Gbit/s) is ahead of everything but chisel-rs's
forwarded-port, SOCKS and `vpn-socks` modes (10.3 to 11.5 Gbit/s) and ssh (6.9); userspace mode is at 4.2 Gbit/s, near
WireGuard's 4.2. On `wan` it reaches 86 to 88 Mbit/s direct and 80 Mbit/s through the relay, below
chisel-rs's 93. It uses 138 to 171 MB of memory against chisel's 45 and takes 3.4 to 4.0 s to join
and find a direct path (5.8 to 7.6 s through the relay), against chisel's 0.05 to 0.74 s.

### Where chisel loses, and why

| Gap | Numbers (v0.4.1) | Why |
|---|---|---|
| `vpn-tun`, `lan`: download | 1.3 Gbit/s, against WireGuard 4.2 and Tailscale kernel 6.4; upload is 3.2, so download is 2.4 times slower than upload | The client terminates the device's TCP in a userspace stack (smoltcp) and carries each connection as a stream (decision 0007 §1): every byte crosses the device, the stack and the SSH channel in user space. The kernel tunnels copy it once. Why download is the slower way is not profiled; the client's stack receiving and acknowledging it is the likely place. |
| Connect time on `wan` | TUN 737 ms, `vpn-socks` 532, forwarded port 371 to 411, QUIC 438; WireGuard 172 | A chisel connection is a TCP handshake, an HTTP upgrade, an SSH key exchange, authentication, then the VPN setup, each waiting round trips (40 ms each here): a fresh client reaches its first answer in about nine for the plain tunnel (368 ms) and thirteen for the TUN (538 ms), the connect column's first start in eighteen. WireGuard needs one. Tailscale is slower than all of them. |
| QUIC on `lan` | 5.6 Gbit/s, Tailscale kernel 6.4 | Per-packet cost of QUIC in user space; it is still ahead of WireGuard (4.2). |

Not gaps: on `wan` every chisel-rs mode fills the link (93 Mbit/s against WireGuard's 88.6), and the
Go client's upload on `wan` (64.7) is what chisel-rs fixed, not what it lost. Host CPU on `wan` is
2.0 s for the TUN against WireGuard's 4.3 and Tailscale's 2.7 to 18.9 (userspace through the relay).

