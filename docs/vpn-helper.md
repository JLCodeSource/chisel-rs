# The TUN helper (`chisel-tun-helper`)

Decision [0007](decisions/0007-vpn-mode.md) §8 (crs-10g.5). To route a machine's traffic through
the VPN, something has to create a TUN device and add routes, and that needs `CAP_NET_ADMIN`.
Running the whole chisel client as root for that is a large privilege for a client that parses
network input. The helper is the small alternative: a separate binary that holds the capability,
and a client that holds none.

```text
 unprivileged chisel client                    chisel-tun-helper (CAP_NET_ADMIN only)
        │   open-tun chisel0 1400                      │
        ├─────────────── Unix socket ─────────────────▶│  creates /dev/net/tun, sets MTU, up
        │◀──── ok + the TUN's fd (SCM_RIGHTS) ─────────┤
        │   route-add chisel0 10.0.0.0/8               │
        ├─────────────────────────────────────────────▶│  ip route add 10.0.0.0/8 dev chisel0
```

The client reads and writes packets on the descriptor it received; the helper never sees them. It
has no network code of its own: its only inputs are the commands on its Unix socket.

## Commands

One text line each, at most 256 bytes; a reply is `ok` or `err <why>`.

| Command | Does |
| --- | --- |
| `open-tun <name> <mtu>` | creates the TUN (MTU 576 to 9000), brings it up, and returns its descriptor with the `ok` |
| `addr <name> <addr>/<len>` | gives the TUN an address |
| `route-add <name> <prefix>` | routes a prefix through the TUN |
| `route-del <name> <prefix>` | removes a route this connection added |
| `close <name>` | removes the routes this connection added and forgets the TUN |

A connection can only address the TUNs it opened itself, and the routes it added are removed when
it closes the TUN or drops. The device itself is not persistent: it goes when the last
descriptor of it closes, so a crashed client leaves nothing behind.

## Who may use it

The helper asks the kernel for the peer's uid (`SO_PEERCRED`), which the peer cannot forge, and
serves it only if the uid was named with `--allow-user NAME` or `--allow-uid UID`. It has no
default: started without one, it refuses to run. A peer that is not allowed gets
`err not allowed` for every command. The socket's file mode is 0666 on purpose: the uid check is
the authentication, and the mode of its directory can narrow who can reach it.

The names it will create start with a prefix (`--tun-prefix`, default `chisel`) and are at most
15 letters, digits, `-`, `_` and `.`, so it cannot be asked to touch `eth0`. One connection may
hold at most 4 TUNs and 256 routes.

## Install (Linux, systemd)

Each Linux release archive (`chisel-rs_<version>_linux_<arch>[_musl].tar.gz`) holds the helper
and its unit beside `chisel`. Check the archive against the release's `SHA256SUMS` (and with
`gh attestation verify`, see the README), unpack it, and install:

```bash
sha256sum -c --ignore-missing SHA256SUMS
tar -xzf chisel-rs_<version>_linux_x86_64.tar.gz
cd chisel-rs_<version>_linux_x86_64
sudo install -m 0755 chisel-tun-helper /usr/local/bin/
sudo install -m 0644 chisel-tun-helper.service /etc/systemd/system/
sudo systemctl edit --full chisel-tun-helper.service   # set --allow-user to your account
sudo systemctl enable --now chisel-tun-helper
```

The helper is not on crates.io (a root-capable daemon is not something to `cargo install`).
To build it from a checkout instead, `cargo build --release -p chisel-rs-tun-helper` puts the
binary in `target/release/` (in `target/<triple>/release/` with `--target`), and the unit is
`crates/tun-helper/systemd/chisel-tun-helper.service`: install both as above.

The unit, `chisel-tun-helper.service`, runs as a dynamic user that holds `CAP_NET_ADMIN` and
nothing else (`AmbientCapabilities`, `CapabilityBoundingSet`, `NoNewPrivileges`). It may open
only `/dev/net/tun`, use only Unix and netlink sockets (`RestrictAddressFamilies`), and cannot
write to the file system. It stays in the host's network namespace: a `PrivateNetwork=` would put
the TUN where nothing can reach it. The socket is `/run/chisel-tun-helper/helper.sock`.

The helper runs `ip` for the MTU, addresses and routes, by absolute path, with its arguments as
an array and an empty environment, never through a shell.

## The client side

The library `chisel_tun_helper::client::Helper` connects to the socket and returns the TUN as an
`OwnedFd`:

```rust,ignore
let helper = chisel_tun_helper::client::Helper::connect("/run/chisel-tun-helper/helper.sock")?;
let fd = helper.open_tun("chisel0", 1400)?;
helper.add_route("chisel0", "10.0.0.0/8".parse()?)?;
// `fd` is the packet device: hand it to the VPN engine.
```

Handing that descriptor to the client's packet-device engine is `Tun::from_fd(name, mtu, fd)`
(the name and MTU asked of `open_tun`), then `into_device` for `VpnConfig::new`. The `chisel`
binary does it for a descriptor passed down by a launcher: `chisel client --extended
--vpn-tun-fd N` (Linux, a build with the `vpn` feature; see [vpn-tun.md](vpn-tun.md)). A
launcher that asks this helper for the TUN and routes (`Helper::open_tun`, `add_route`) and then
starts the client with the descriptor open is the unprivileged client with no `CAP_NET_ADMIN`.
Whether to publish this crate so such launchers can depend on it is the maintainer's open
question (it is `publish = false` today).

## Not yet

- **macOS (launchd)** and **Windows (a service)**: the helper is Linux-only. A macOS daemon would
  create a `utun` and pass it the same way; Windows has no descriptor passing, so it needs a
  different handoff. Both are follow-on beads.
- **Socket activation** (`LISTEN_FDS`), so the helper can start on demand.

## Tests

Unit tests cover the command parsing, the name rules, the peer-uid check, descriptor passing over
a socketpair and whole sessions against a recording backend, none of which need root. The
real-TUN test (`crates/tun-helper/tests/real_tun.rs`) needs root and `/dev/net/tun`, and skips
with its reason otherwise; CI runs it under `sudo` in `rust.yml` (job `real-tun`) and fails the job if it
skipped.
