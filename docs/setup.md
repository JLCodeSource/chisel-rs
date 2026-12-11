# Setting boxes up: `chisel setup`, invite and join

chisel-rs only (decision [0015](decisions/0015-fleet-admin.md) §16 and §17). `chisel help setup`
is the short form of this page.

## The server

```bash
chisel setup --role server --url https://chisel.example.com --offers
```

```bash
chisel server
```

`setup` writes `~/.config/chisel/config.json` and, beside it, the host key and an empty identities
file. `--offers` lets joined boxes offer networks to each other (the VPN's offers); without it they
cannot. TLS is not set up for you: SSH already encrypts the session and the new box pins the
server's fingerprint. For `https`, add `tls_key` and `tls_cert` (or `tls_domain`) to the `server`
section, or put the server behind a proxy that ends TLS.

## A new box

On the server, name the box and what it may do:

```bash
chisel invite gateway --offer 192.168.1.0/24
```

On the new box, paste the line it printed, and say what you want to offer:

```bash
chisel join <token> --offer 192.168.1.0/24
```

```bash
chisel client
```

| Invite flag | The box may |
|---|---|
| (none) | sign in, and nothing else |
| `--offer NET` | offer `NET` to the other boxes |
| `--reach NAME:NET` | reach `NET` as `NAME` offers it (SOCKS5 on `127.0.0.1:1080` by default) |
| `--allow NET` | reach `NET` through the server |
| `--remote REGEX` | ask for port forwards matching `REGEX`, as in an authfile |

`--ttl` sets how long the token works (15 minutes by default, 24 hours at most), and
`chisel invite <name> --revoke` withdraws it. A box with a key already:
`chisel key send <token> --identity <file>`.

## The config file

The keys of `server` and `client` are that command's long flags (`_` or `-`); a switch is `true`
and a repeatable flag a list. `client` also holds `server` and `remotes`. A flag on the command
line wins over the file, as does an environment variable the flag reads. `--config` or
`$CHISEL_CONFIG` names another file. A running `chisel` restarts its server or client when the file
changes, and keeps its settings if the new file does not load.

Without `--config`, `chisel client <server> ...` ignores the file: a command that names its server
means what it says.
