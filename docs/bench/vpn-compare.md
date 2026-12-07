# chisel against popular VPNs

How the chisel modes compare with WireGuard, OpenVPN and ssh on an emulated link. Method, contenders
and how to rerun it are in [docs/vpn-bench.md](../vpn-bench.md); the numbers below are spliced in from a
Bench-VPN run.

<!-- VPNBENCH:START -->
Run [47917755934](https://github.com/JLCodeSource/chisel-rs/actions/runs/47917755934) of the Bench-VPN workflow (2026-12-07), on `bead/crs-ysxe` (the v0.3.0 code plus the harness fixes for wireguard that the first run, [47913516406](https://github.com/JLCodeSource/chisel-rs/actions/runs/47913516406) on `main`, showed it needed). A GitHub-hosted `ubuntu-latest` runner, 5 s of bulk data each way; every contender produced numbers. A shared runner is noisy: read the ratios, not the digits. On `lan` the host CPU column counts the whole runner.

### lan

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 60.5 | 0.1 | 0.1 | 0.0 | 8221.7 | 7508.0 | 26.9 | 47.5 |
| chisel-rs socks | 59.6 | 0.1 | 0.2 | 0.0 | 8684.0 | 7777.6 | 26.9 | 50.1 |
| chisel-rs vpn-socks | 63.2 | 0.1 | 0.1 | 0.0 | 7922.1 | 7108.6 | 27.8 | 49.6 |
| go chisel ws | 61.3 | 0.1 | 0.2 | 0.0 | 3640.7 | 3083.1 | 27.4 | 39.9 |
| go chisel socks | 62.2 | 0.1 | 0.2 | 0.0 | 3653.4 | 2957.3 | 27.1 | 41.8 |
| wireguard (kernel) | 58.0 | 0.1 | 0.1 | 0.0 | 2432.3 | 2389.4 | 31.0 | n/a |
| openvpn udp | 2110.6 | 0.1 | 0.1 | 0.0 | 957.5 | 954.2 | 21.4 | 22.6 |
| openvpn tcp | 3208.8 | 0.1 | 0.1 | 0.4 | 763.1 | 742.8 | 20.3 | 22.8 |
| ssh socks | 262.8 | 0.1 | 0.1 | 0.0 | 4549.2 | 4487.6 | 23.1 | 20.0 |

### wan (delay 20ms rate 100mbit each way)

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 409.0 | 40.5 | 40.8 | 0.1 | 93.3 | 93.1 | 1.6 | 33.4 |
| chisel-rs socks | 449.4 | 40.5 | 40.9 | 0.1 | 93.2 | 93.2 | 1.3 | 33.7 |
| chisel-rs vpn-socks | 542.6 | 40.4 | 40.8 | 0.1 | 93.2 | 93.0 | 1.3 | 34.7 |
| go chisel ws | 414.0 | 40.4 | 40.8 | 0.1 | 93.1 | 64.8 | 2.2 | 38.0 |
| go chisel socks | 494.6 | 40.5 | 40.8 | 0.1 | 93.1 | 65.2 | 2.7 | 37.5 |
| wireguard (kernel) | 181.4 | 40.4 | 40.8 | 0.2 | 88.7 | 88.5 | 4.7 | n/a |
| openvpn udp | 2216.9 | 40.3 | 40.5 | 0.1 | 89.0 | 89.0 | 4.4 | 22.6 |
| openvpn tcp | 3448.9 | 40.5 | 40.8 | 2.6 | 53.2 | 52.6 | 3.0 | 22.7 |
| ssh socks | 541.9 | 40.3 | 40.5 | 0.1 | 93.2 | 65.4 | 1.8 | 20.1 |

### lossy (delay 20ms loss 1% rate 100mbit each way)

| Contender | connect ms | latency median ms | latency p95 ms | jitter ms | download Mbit/s | upload Mbit/s | host CPU s | tunnel RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Better** | ↓ lower | ↓ lower | ↓ lower | ↓ lower | ↑ higher | ↑ higher | ↓ lower | ↓ lower |
| chisel-rs ws | 409.2 | 40.4 | 40.8 | 0.1 | 9.6 | 5.9 | 1.1 | 33.1 |
| chisel-rs socks | 449.2 | 40.4 | 40.6 | 25.2 | 4.4 | 3.5 | 1.2 | 32.4 |
| chisel-rs vpn-socks | 541.5 | 40.4 | 40.5 | 5.1 | 4.2 | 3.8 | 0.9 | 33.2 |
| go chisel ws | 410.8 | 40.4 | 40.5 | 9.9 | 4.3 | 3.6 | 1.1 | 37.5 |
| go chisel socks | 736.6 | 40.4 | 40.5 | 0.1 | 4.4 | 4.7 | 1.1 | 37.6 |
| wireguard (kernel) | 179.6 | 40.6 | 40.9 | 10.0 | 5.0 | 3.5 | 1.1 | n/a |
| openvpn udp | 2254.1 | 40.5 | 40.8 | 20.0 | 2.6 | 3.7 | 1.2 | 22.5 |
| openvpn tcp | 3436.1 | 40.6 | 120.6 | 13.2 | 3.7 | 3.0 | 1.2 | 22.6 |
| ssh socks | 540.3 | 40.6 | 40.9 | 10.1 | 6.7 | 3.5 | 1.9 | 20.6 |

<!-- VPNBENCH:END -->
