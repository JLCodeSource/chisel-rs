"""The command lines and config of the Tailscale contenders of scripts/vpn_bench.py (crs-t1s2).

The control server is a headscale in the server namespace, with its own embedded relay (DERP)
and no other: no external coordination service, no account, and nothing is sent off the runner
(the namespaces have no route out, and tailscaled's log upload is off). Kept apart from the
harness, which runs these: no process is started here.
"""

import json

PORT = 8443
STUN_PORT = 3478
SOCKS_PORT = 1055
DEVICES = {"server": "tsbench-s", "client": "tsbench-c"}


def login_server(address):
    return f"https://{address}:{PORT}"


def headscale_config(work, address):
    """headscale's config.yaml: TLS with the harness's own certificate, its embedded relay only,
    no DERP map from Tailscale, no DNS, no update check and no log upload."""
    return f"""server_url: {login_server(address)}
listen_addr: {address}:{PORT}
metrics_listen_addr: 127.0.0.1:9090
grpc_listen_addr: 127.0.0.1:50443
noise:
  private_key_path: {work}/noise.key
prefixes:
  v4: 100.64.0.0/10
  v6: fd7a:115c:a1e0::/48
  allocation: sequential
derp:
  server:
    enabled: true
    region_id: 999
    region_code: headscale
    region_name: Harness DERP
    verify_clients: true
    stun_listen_addr: "{address}:{STUN_PORT}"
    private_key_path: {work}/derp.key
    automatically_add_embedded_derp_region: true
    ipv4: {address}
  urls: []
  paths: []
  auto_update_enabled: false
disable_check_updates: true
database:
  type: sqlite
  sqlite:
    path: {work}/db.sqlite
tls_cert_path: {work}/tls.crt
tls_key_path: {work}/tls.key
log:
  level: info
policy:
  mode: file
  path: ""
dns:
  magic_dns: false
  base_domain: bench.internal
  override_local_dns: false
  nameservers:
    global: []
unix_socket: {work}/headscale.sock
unix_socket_permission: "0770"
logtail:
  enabled: false
"""


def tailscaled_argv(binary, state, mode, ca, side="client", socks=None):
    """tailscaled for one side, trusting the harness's certificate: "userspace" (no device, an
    optional SOCKS5 server) or "kernel" (a TUN device)."""
    argv = [
        "env", f"SSL_CERT_FILE={ca}", "TS_NO_LOGS_NO_SUPPORT=true", binary,
        "--no-logs-no-support", f"--statedir={state}", f"--socket={state}.sock", "--port=0",
    ]
    if mode == "userspace":
        argv.append("--tun=userspace-networking")
        if socks:
            argv.append(f"--socks5-server=127.0.0.1:{socks}")
    else:
        argv.append(f"--tun={DEVICES[side]}")
    return argv


def up_argv(tailscale, socket, address, key, hostname):
    return [
        tailscale, f"--socket={socket}", "up", f"--login-server={login_server(address)}",
        f"--authkey={key}", f"--hostname={hostname}", "--accept-dns=false", "--timeout=30s",
    ]


def ping_argv(tailscale, socket, peer, direct):
    """`tailscale ping`: one ping for the first answer by any path, or (direct) pings a second
    apart until a direct path answers. Without --until-direct every one of --c pings is sent."""
    return [
        tailscale, f"--socket={socket}", "ping", "--c=60" if direct else "--c=1",
        f"--until-direct={'true' if direct else 'false'}", "--timeout=1s", peer,
    ]


def peer_path(status_json):
    """How the one peer in `tailscale status --json` is reached: "direct", "derp" or None."""
    for peer in (json.loads(status_json).get("Peer") or {}).values():
        if peer.get("CurAddr"):
            return "direct"
        if peer.get("Relay"):
            return "derp"
    return None
