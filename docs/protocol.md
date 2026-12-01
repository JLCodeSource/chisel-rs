# chisel-v3 wire protocol

Reverse-engineered from the Go reference implementation in `upstream/chisel/`. Every claim cites
`file:line` of that source (paths relative to `upstream/chisel/`). Where behaviour is defined by a dependency (`golang.org/x/crypto/ssh`
v0.55.0, `gorilla/websocket` v1.5.3, per `go.mod:10,16`) rather than chisel itself, the citation is
to the dependency and is marked **(dep)**. A Rust port must reproduce those dependency behaviours
too, because the Go peer relies on them.

For operator-visible behaviour (flags, environment, help/version, endpoints, log lines) and its
conformance coverage see [behaviour.md](behaviour.md).

Items that the Go source documents misleadingly, or that are easy to get wrong, are collected in
[Gotchas](#gotchas) at the end.

## 1. Layering

```
TCP  ->  [TLS, optional]  ->  HTTP/1.1 Upgrade  ->  WebSocket (binary msgs)  ->  SSH  ->  chisel channels
```

* Server listens on TCP, optionally wrapped in TLS (`server/server_listen.go:46-54`).
* Client dials `ws://` or `wss://` (`client/client.go:83-91`, `client/client_connect.go:89-103`).
* The WebSocket is adapted into a byte stream (`share/cnet/conn_ws.go:27-33`) and the SSH protocol
  runs on that stream: `ssh.NewClientConn` (`client/client_connect.go:110`) / `ssh.NewServerConn`
  (`server/server_handler.go:63`).
* One WebSocket == one SSH connection == one tunnel session (`server/server_handler.go:159-181`).

## 2. HTTP / WebSocket layer

### 2.1 Client URL handling
* If the server string does not start with `http`, `http://` is prepended (`client/client.go:76-78`).
* Scheme `http`→`ws`, `https`→`wss` (`strings.Replace(u.Scheme, "http", "ws", 1)`, `client/client.go:84`).
* If the host has no `:port` suffix, port `443` is appended for `wss`, else `80` (`client/client.go:86-92`).
  The path of the URL is preserved (the dialer uses `u.String()`, `client/client.go:102`,
  `client/client_connect.go:103`), so servers behind path-routing proxies work.

### 2.2 Upgrade request (client → server)
* Standard RFC 6455 handshake via `websocket.Dialer.DialContext(ctx, url, headers)`
  (`client/client_connect.go:103`) **(dep)**.
* `Sec-WebSocket-Protocol: chisel-v3` — `Subprotocols: []string{chshare.ProtocolVersion}`
  (`client/client_connect.go:91`), where `ProtocolVersion = "chisel-v3"` (`share/version.go:12`).
* Extra headers from `--header` (`main.go:331-337`, `setHeader` at `main.go:225-233`) are passed as
  the dial request headers (`client/client_connect.go:103`, `client/client.go:43`).
  `--hostname` sets the `Host` header **and** the TLS ServerName (`main.go:341-344`).
* Handshake timeout: `CHISEL_WS_TIMEOUT`, default 45s (`client/client_connect.go:90`).
* Buffer sizes: `CHISEL_WS_BUFF_SIZE` (default 0 = library default) both sides
  (`client/client_connect.go:93-94`, `server/server.go:51-52`).
* Optional outbound proxy: HTTP CONNECT, or SOCKS5 via `socks://`, `socks5://`, `socks5h://` (all
  equivalent, DNS resolved by the proxy) (`client/client.go:280-310`).

### 2.3 Server routing (`handleClientHandler`, `server/server_handler.go:19-49`)
For every HTTP request, in order:
1. `Upgrade` header lower-cased equals `websocket` **and** `Sec-WebSocket-Protocol` header equals
   `chisel-v3` exactly → chisel session (`server_handler.go:21-27`). The comparison is on the raw
   header string, so a client offering several subprotocols (`a, chisel-v3`) does not match.
2. Upgrade header is `websocket` but the protocol differs → log
   `ignored client connection using protocol '%s', expected '%s'` and **fall through**
   (`server_handler.go:28-30`). The client is not told; it receives whatever step 3/4/5 produces.
3. If `--backend` (`Config.Proxy`) is set: reverse-proxy the request there (`server_handler.go:33-36`).
   The proxy director forces scheme and `Host` to the backend and keeps the path
   (`server/server.go:122-137`). The backend URL must have a host (`server.go:127-129`).
4. Otherwise, by path: `/health` → body `OK\n`; `/version` → `chshare.BuildVersion`
   (`server_handler.go:38-45`). No status line is set explicitly, so 200.
5. Anything else → `404` with body `Not found` (`server_handler.go:47-48`).

### 2.4 Server upgrade
* `upgrader.Upgrade(w, req, nil)` with `CheckOrigin` always true (`server/server.go:49-53`,
  `server_handler.go:55`). No subprotocol is selected by the upgrader (`nil` response header), but
  see Gotchas #4: the Go client does not require an echoed subprotocol.

### 2.5 WebSocket ↔ byte-stream adaptation (`share/cnet/conn_ws.go`)
* **Write**: every `Write(b)` becomes exactly one **binary** WebSocket message (`conn_ws.go:77-83`).
  No coalescing, no splitting: message boundaries follow the SSH library's write calls.
* **Read**: reads whole messages; if the message is larger than the caller's buffer the remainder
  is buffered and served first on the next read (`conn_ws.go:47-75`). Message boundaries carry no
  meaning on read; a conforming peer must treat the sequence of messages as one byte stream.
* **Read limit**: `CHISEL_WS_READ_LIMIT`, default `2 * 256 KiB = 524288` bytes per message
  (`conn_ws.go:16-43`); `0` disables, negatives fall back to the default. A larger message closes
  the connection (**dep**, gorilla `SetReadLimit`). A Rust implementation's write chunking should
  stay well below this.
* Both ends use this adapter (`client_connect.go:107`, `server_handler.go:60`).

### 2.6 TLS
* Server: enabled by `--tls-key/--tls-cert` or `--tls-domain` (LetsEncrypt); mTLS via `--tls-ca`
  (`server/server_listen.go:16-58,89-135`).
* Client: only applies when scheme is `wss` (`client/client.go:120`); options `--tls-skip-verify`,
  `--tls-ca`, `--tls-cert/--tls-key` (both required together, `client.go:141-149`), server name
  from `--hostname` (`client.go:122-124`).
* TLS is independent of, and in addition to, the SSH-level host-key fingerprint (§3.3).

## 3. SSH layer

The SSH transport is stock SSH-2 from `golang.org/x/crypto/ssh` **(dep)** with chisel-specific
settings below. Any SSH-2 implementation that can honour the settings is wire compatible.

### 3.1 Version identification strings
* Client sends `SSH-chisel-v3-client` (`client/client.go:191`: `"SSH-" + ProtocolVersion + "-client"`).
* Server sends `SSH-chisel-v3-server` (`server/server.go:117`: `"SSH-" + ProtocolVersion + "-server"`).
* Each followed by `\r\n` (`x/crypto/ssh/transport.go:321` **(dep)**).
* Note these are **not** `SSH-2.0-...`. The strings are hashed verbatim into the key-exchange
  exchange hash, so a port **must** send exactly these bytes or the handshake fails with a
  signature/MAC error. x/crypto only requires the peer's line to start with `SSH-`
  (`x/crypto/ssh/transport.go:335-357` **(dep)**, max 255 bytes, `:332`), so the Go side does not
  check the `chisel-v3` text. Treat the protocol-version mismatch as detected only by the
  WebSocket subprotocol (§2.3).

### 3.2 Authentication
* Method: **password only**. Client: `ssh.Password(pass)` (`client/client.go:190`). Server:
  `PasswordCallback: server.authUser` (`server/server.go:118`). No `NoClientAuth`, no public-key
  auth, no keyboard-interactive.
* Client credentials come from `--auth user:pass` split at the **first** `:`
  (`settings.ParseAuth`, `share/settings/user.go:10-16`). With no `:` both are empty. If `--auth`
  is non-empty but the user part is empty the client fails: `invalid auth string, expected <user>:<pass>`
  (`client/client.go:184-187`). With no `--auth` the SSH user is `""` and password `""`.
* Server `authUser` (`server/server.go:198-217`):
  * If the user index is empty → accept everyone, `Permissions` nil (`:201-203`). The SSH layer
    still performs the password method, with whatever the client sent.
  * Else look up `c.User()`; compare password with `subtle.ConstantTimeCompare`
    (`:205-207`). Failure logs `Login failed for user %q (%s)` and returns
    `invalid authentication for username: %s` (`:208-210`). The SSH client sees
    an error from x/crypto containing `unable to authenticate` (**dep** text; the client matches on
    that substring, `client/client_connect.go:113-115`, and logs `Authentication failed`).
  * Success returns `Permissions{Extensions: {"user": name}}` (`:214-216`); the handler
    re-resolves the user from the index (`server_handler.go:68-81`, §4.3).
* Users: `--auth` creates a pinned user with allow-all (`server/server.go:64-72`); `--authfile`
  JSON is `{"user:pass": ["regex", ...]}` where `""` and `"*"` mean allow-all
  (`share/settings/users.go:210-237`); a user with an empty name is rejected
  (`users.go:218-220`). `HasAccess` is "any regex matches" (unanchored) (`share/settings/user.go:24-33`).

### 3.3 Host key and fingerprint
* Host key type: **ECDSA P-256** (`ecdsa.GenerateKey(elliptic.P256(), ...)`,
  `share/ccrypto/keys_helpers.go:45-51`), serialized as SEC1 `EC PRIVATE KEY` PEM
  (`keys_helpers.go:65-72`) and parsed with `ssh.ParsePrivateKey` (`server/server.go:109`). SSH
  algorithm name is therefore `ecdsa-sha2-nistp256` **(dep)**. Only this single host key is
  registered (`server.go:120`).
* Key sources (`server/server.go:78-106`): `--keyfile` (PEM file, or the inline `ck-` chisel key
  string, `:81-99`); else `--key` seed → deterministic key (`ccrypto.Seed2PEM`); else random.
* Chisel key format `ck-<base64-raw-std(SEC1 DER)>` (`keys_helpers.go:13,53-63,74-84`).
* Deterministic seed → key derivation (needed for `--key` compatibility): `NewDetermRand`
  (`share/ccrypto/determ_rand.go:14-45`): start with `next = seed`; 2048 times (`DetermRandIter`,
  `:12,18-20`) compute `SHA-512(next)` and split the 64-byte digest into `next` (first 32 bytes)
  and `out` (last 32 bytes) (`:42-45`). `Read` then repeats that step, appending each `out` until
  the buffer is full (`:31-40`). `GenerateKeyGo119` (`share/ccrypto/generate_key_go119.go:13-42`)
  reads `256/8 + 8 = 40` bytes, computes `k = (big-endian(bytes) mod (N-1)) + 1` where `N` is the
  P-256 group order, and uses `k` as the private scalar (the public point is `k·G`). Key file
  fixtures belong to bead crs-59x.
* **Fingerprint** = `base64.StdEncoding(SHA256(pubkey.Marshal()))` — 44 chars, trailing `=`
  (`share/ccrypto/keys.go:31-35`). `pubkey.Marshal()` is the SSH wire-format public key blob
  (string `"ecdsa-sha2-nistp256"`, string `"nistp256"`, string uncompressed point), **not** the
  PEM. Note this equals the part after `SHA256:` in OpenSSH output, but with standard (padded)
  base64.
* Client check (`client/client.go:216-235`, installed as `HostKeyCallback`, `:192`):
  * `--fingerprint` empty → accept any key (`:217-220`).
  * Try `base64.StdEncoding.DecodeString(expect)`; on `CorruptInputError` treat as **legacy MD5**
    colon form and compare the full 16-octet `aa:bb:...` lowercase-hex of `md5(pubkey.Marshal())`;
    prefix matches are rejected (`:222-226,237-252`). Logs a deprecation message with the SHA256
    fingerprint.
  * Other decode error → `Error decoding fingerprint: %w` (`:226-228`).
  * Mismatch → error `Invalid fingerprint (<got>)` (`:229-231`).
  * Server logs its fingerprint at startup: `Fingerprint <fp>` (`server/server.go:163`).
* SSH handshake timeout on the client: `CHISEL_SSH_TIMEOUT`, default 30s (`client/client.go:193`).

## 4. Chisel handshake: the `config` global request

Directly after SSH auth completes, **the client** sends one SSH *global request* and waits for the
reply; the server waits for it ("reverse of server handshake" comments,
`client_connect.go:122`, `server_handler.go:82`).

### 4.1 Request (client → server)
* Type string: `"config"`, `want_reply = true` (`client/client_connect.go:126-130`).
* Payload: JSON from `settings.EncodeConfig` = `json.Marshal(Config)` (`share/settings/config.go:22-26`).
  Compact (no whitespace), keys in struct order.

```go
type Config struct { Version string; Remotes }          // config.go:8-11
type Remote struct {                                     // remote.go:38-42
    LocalHost, LocalPort, LocalProto    string
    RemoteHost, RemotePort, RemoteProto string
    Socks, UDPSocks, Reverse, Stdio     bool
}
```

`Remotes` is an embedded slice, so it serializes as a field named `Remotes` (verified by running
`EncodeConfig`). Example (three remotes shown, produced from `3000`, `R:8080:localhost:80`,
`1.1.1.1:53/udp`):

```json
{"Version":"1.2.3","Remotes":[
 {"LocalHost":"0.0.0.0","LocalPort":"3000","LocalProto":"tcp","RemoteHost":"127.0.0.1","RemotePort":"3000","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false},
 {"LocalHost":"0.0.0.0","LocalPort":"8080","LocalProto":"tcp","RemoteHost":"localhost","RemotePort":"80","RemoteProto":"tcp","Socks":false,"UDPSocks":false,"Reverse":true,"Stdio":false},
 {"LocalHost":"0.0.0.0","LocalPort":"53","LocalProto":"udp","RemoteHost":"1.1.1.1","RemotePort":"53","RemoteProto":"udp","Socks":false,"UDPSocks":false,"Reverse":false,"Stdio":false}]}
```
(Line breaks added for readability; on the wire it is one line.)

Field notes:
* `Version` = `chshare.BuildVersion` (`client/client.go:99-101`; default `"0.0.0-src"`, `share/version.go:17`).
* Empty remote list marshals as `"Remotes":null` (verified). `DecodeConfig` accepts null/missing.
* A socks remote has empty `RemoteHost`/`RemotePort`, `Socks:true`, local defaults
  `127.0.0.1:1080` (`remote.go:112-119`); `udpsocks` additionally sets `UDPSocks:true`
  (`remote.go:63-67`). `LocalProto`/`RemoteProto` are always `"tcp"` or `"udp"` after decode
  (`remote.go:129-134`); cross-protocol is rejected client-side (`:135-140`).
* Stdio: `Stdio:true`; the `Local*` fields hold defaults, local side is the process stdio
  (`remote.go:69-72,217-220`).
* Decoding on the server is lenient `json.Unmarshal` into the same structs
  (`config.go:13-20`): Go matches keys **case-insensitively** and ignores unknown keys. Any failure
  → error text `Invalid JSON config` from `DecodeConfig`, replaced by `invalid config` in the reply
  (`server_handler.go:109-113`).
* The remote CLI string syntax (`3000`, `R:...`, `stdio:...`, `/udp`, `socks`, `udpsocks`) is
  parsed by `DecodeRemote` (`remote.go:46-151`) and is a client concern only; the wire carries the
  parsed struct. `Remote.Encode()`/`String()` forms (`remote.go:186-214`) appear only in logs and
  in the access check (§4.3).

### 4.2 Server processing (`handleWebsocket`, `server/server_handler.go:52-199`)
1. Wait for the first global request, timeout `CHISEL_CONFIG_TIMEOUT` (default 10s)
   (`:85-93`). On timeout: close, no reply. On closed channel (nil request): close (`:94-100`).
2. If `r.Type != "config"` → reply **failure**, payload `expecting config request` (`:105-108`).
3. Decode JSON; failure → reply failure, payload `invalid config` (`:109-113`).
4. Version comparison is **informational only**: both strings have a leading `v` trimmed; if they
   differ and neither is empty/`0.0.0*`, log `Client version (%s) differs from server version (%s)`
   (`:114-123`). A mismatch never rejects. (Protocol incompatibility is signalled only by the
   subprotocol, §2.3.)
5. Per remote, in order (`:124-146`), first failure replies failure and stops:
   1. If authenticated user ≠ nil: `user.HasAccess(r.UserAddr())` else
      `access to '%s' denied` (`:128-134`). `UserAddr()` is `"R:<LocalHost>:<LocalPort>"` for
      reverse, `"socks"` for socks (note: UDP socks too), else `"<RemoteHost>:<RemotePort>"`
      (`remote.go:243-251`).
   2. `Reverse` and server lacks `--reverse` → `Reverse port forwarding not enabled on server`
      (`:136-140`).
   3. `Reverse` and server cannot bind the listener (probe via `net.Listen`/`ListenUDP` on
      `Local()`, then close) → `Server cannot listen on <remote.String()>` (`:142-145`,
      `remote.go:254-278`).
6. All valid → reply **success** with no payload (`:148`).

### 4.3 Reply semantics
* Success: SSH `REQUEST_SUCCESS` (msg 81), empty data.
* Failure: SSH `REQUEST_FAILURE` (msg 82) **with the error string as trailing data**.
  Standard RFC 4254 §4 failure carries no data; x/crypto defines `globalRequestFailureMsg{Data
  []byte "rest"}` (`x/crypto/ssh/messages.go:296-298` **(dep)**) and `Request.Reply(false, payload)`
  forwards it (`x/crypto/ssh/channel.go:97-107` **(dep)**). The client returns
  `errors.New(string(configerr))` when the reply payload is non-empty (`client_connect.go:135-137`).
  A Rust SSH stack must therefore read and write the payload bytes of `REQUEST_FAILURE`.
* Client treats a transport error as `Config verification failed` (`client_connect.go:131-134`).
  Note the client's check is `len(configerr) > 0`, not the success flag (so a failure reply with an
  empty payload would be treated as success by the Go client — never produced by the Go server).
* After success the client logs `Connected (Latency ...)` (`:138`) and hands the SSH connection to
  the tunnel (`:140`).
* Authenticated user is resolved before the config wait; if the user disappeared from the index
  (authfile reload) the connection is closed after auth (`server_handler.go:68-81`).

### 4.4 Post-config tunnel setup
Server (`server_handler.go:158-191`): tunnel config is `Inbound = --reverse`, `Outbound = true`,
`Socks = --socks5`, `KeepAlive = --keepalive` (`:159-165`); with a user it also installs a
per-channel ACL that re-resolves the user from the index on every channel (`:166-175`). Then it
binds the SSH conn and, for every `Reverse:true` remote in the config, binds a listener on the
**server** (`c.Remotes.Reversed(true)`, `:185-190`) whose accepted connections open channels
**towards the client**.

Client (`client/client.go:195-202`): `Inbound = true`, `Outbound = hasReverse`,
`Socks = hasReverse && hasSocks`, `KeepAlive = --keepalive`. Non-reverse remotes are bound locally
on the client (`client.go:270-277`).

So both peers can open channels, and both accept channels subject to `Outbound`. Roles:
* **Entry node** listens on a port and opens a `chisel` channel per connection.
* **Exit node** receives the channel, dials the destination, and pipes.
* Forward remote: client is entry, server is exit. Reverse remote: server is entry, client is exit.

## 5. Channels

### 5.1 Channel type
Only one channel type is used: `"chisel"` (`share/tunnel/tunnel_in_proxy.go:174`,
`tunnel_in_proxy_udp.go:249`, `socks_proxy.go:239`). The exit node does **not** inspect the
channel type; it handles every incoming channel the same way (`tunnel_out_ssh.go:35-111`). No
channel-level requests are used; the exit node discards them (`ssh.DiscardRequests`,
`tunnel_out_ssh.go:89`, and entry side `tunnel_in_proxy.go:179`).

### 5.2 Destination string
The *extra data* of the `CHANNEL_OPEN` message is the UTF-8 destination string, no framing, no
terminator (`tunnel_in_proxy.go:174`; read as `string(ch.ExtraData())`, `tunnel_out_ssh.go:41`).

| Remote kind | Extra data | Source |
|---|---|---|
| TCP forward / stdio | `host:port` = `Remote()` → `RemoteHost + ":" + RemotePort` (host defaults to `127.0.0.1` when empty) | `remote.go:228-239`, `tunnel_in_proxy.go:174`; stdio uses the same path, `tunnel_in_proxy.go:113-123,158` |
| UDP forward | `host:port/udp` (single channel per proxy, reused for all packets) | `tunnel_in_proxy_udp.go:246-249` |
| SOCKS5 (TCP CONNECT) | `socks` | `remote.go:232-234`, `socks_proxy.go:235` |
| SOCKS5 UDP ASSOCIATE (udpsocks) | `socks-udp-v1` | `socks.go:18-20`, `socks_proxy.go:236-238` |

Exit-node parsing (`tunnel_out_ssh.go:41-49`):
* `remote == "socks-udp-v1"` → socks-UDP; the ACL address becomes `socks` (`:42,47-49`).
* Else `settings.L4Proto(remote)` strips a case-insensitive trailing `/tcp` or `/udp`
  (`remote.go:172-183`); `proto == "udp"` → UDP.
* `hostPort == "socks"` → SOCKS (TCP) (`:46`).
* Everything else is a TCP dial of `hostPort`.

A `udpsocks` remote never puts the literal `udpsocks` on the wire: `Remote()` would return it
(`remote.go:229-231`) but the proxy handles accepts through `socksProxy`, which chooses `socks` or
`socks-udp-v1` itself (`tunnel_in_proxy.go:149-151`, `socks_proxy.go:235-239`).

### 5.3 Exit-node decision procedure (`tunnel_out_ssh.go:35-111`)
In order:
1. `!Outbound` → **reject** `Prohibited`, message `Denied outbound connection` (`:36-40`).
2. SOCKS requested and exit has no SOCKS server (`--socks5` absent on server; client needs
   `--reverse` remote with socks) → **reject** `Prohibited`, `SOCKS5 is not enabled` (`:50-54`).
3. ACL set and `!ACL(hostPort)` → **reject** `Prohibited`, `access denied` (`:57-64`).
4. Plain TCP only: dial `hostPort` first, timeout `CHISEL_DIAL_TIMEOUT` (default 30s). Failure →
   **reject** `ConnectionFailed` with message `err.Error()` (`:65-78`). The channel is accepted
   only **after** a successful dial.
5. `ch.Accept()`, then dispatch (`:79-104`):
   * socks-UDP: write the 20-byte ready marker `chisel-socks-udp-v1\n` (`socks.go:22-24`,
     `tunnel_out_ssh.go:94-97`), then the framed UDP relay (§7).
   * SOCKS TCP: `go-socks5` `ServeConn` over the channel (`:98-99,113-115`) — i.e. the channel
     carries a stock SOCKS5 byte stream.
   * UDP: gob packets (§6).
   * TCP: bidirectional copy with half-close propagation (`:117-121`, `share/cio/pipe.go:14-50`).

Reject reason codes are the RFC 4254 §5.1 values: Prohibited=1, ConnectionFailed=2
(`x/crypto/ssh/channel.go:113-118` **(dep)**). The reason string travels in
`CHANNEL_OPEN_FAILURE.description`.

### 5.4 Data flow
* TCP: raw bytes of the user connection are written as `CHANNEL_DATA`; EOF is propagated with
  `CHANNEL_EOF` (half-close) in each direction (`share/cio/pipe.go:27-46,52-60`). Any copy error
  closes both sides (`:31-33,41-43`).
* Entry side: on `OpenChannel` error, log `Stream error: ...` and close the user connection
  (`tunnel_in_proxy.go:174-178`). The entry waits up to `CHISEL_SSH_WAIT` (default 35s) for an
  active SSH connection before giving up (`share/tunnel/tunnel.go:111-135`).

## 6. UDP forwarding frame format (gob)

**Encoding is Go `encoding/gob`, not a hand-rolled framing.** Both directions of a UDP channel are
a continuous gob stream, one gob `Encoder` per direction for the lifetime of the channel
(`share/tunnel/udp.go:19-34`, constructed `tunnel_in_proxy_udp.go:257-261`,
`tunnel_out_ssh_udp.go:24-28`).

```go
type udpPacket struct { Src string; Payload []byte }     // udp.go:9-12
func init() { gob.Register(&udpPacket{}) }                // udp.go:14-16
```
Messages are encoded as value `udpPacket{...}` (`udp.go:26-29`) and decoded into `udpPacket`
(`tunnel_out_ssh_udp.go:36-37`, `tunnel_in_proxy_udp.go:148-149`). `gob.Register` is irrelevant
for concrete (non-interface) encoding and adds no bytes.

### 6.1 Exact bytes
Because a gob stream sends the type definition once, the **first** message on each direction of a
channel is large and later ones are small. Produced by running the same struct through Go
`gob.NewEncoder` (probe program, Go 1.24+; gob wire format is stable):

| Message | Hex |
|---|---|
| 1st: `{Src:"1.2.3.4:5", Payload:"hi"}` | `2a7f030101097564705061636b657401ff800001020103537263010c0001075061796c6f6164010a00000012ff800109312e322e332e343a350102686900` |
| 2nd and later, same value | `12ff800109312e322e332e343a350102686900` |
| any later message, `{Src:"", Payload:nil}` (zero fields omitted) | `03ff8000` |

Structure of the 1st message (`2a 7f ... 12 ff80 ...`):

```
2a                 length of the following message = 42
 7f ...            type-definition message: id -64 (gob signed int; negative means "define type 64"),
                   then a wireType/structType describing "udpPacket" with fields Src (string)
                   and Payload ([]byte); 42 bytes in total
12                 length of the following message = 18
 ff 80             type id 64 (gob signed int encoding of 64)
 01 09 "1.2.3.4:5" field delta 1 (Src), string of length 9
 01 02 "hi"         field delta 1 (Payload), byte slice of length 2
 00                end of struct
```
The hex in the table is the authoritative golden data; the annotation above is a reading aid. A
Rust implementation needs only this gob subset: unsigned/signed gob ints, strings, byte slices, one
struct type with two fields, the one-time type definition, and zero-value omission. Golden-bytes
fixtures belong to bead crs-59x.16.

Behavioural properties a port needs to match:
* The sender and receiver **each keep stream state**; a port cannot re-initialise the encoder per
  packet — the Go decoder would reject a repeated type definition or an omitted one.
  (An encoder per channel, a decoder per channel.)
* Fields equal to the zero value are omitted (`Src:""`, `Payload:nil` or empty →
  `03ff8000`). A decoder must default missing fields to `""` / empty.
* `Src` is the **client-side peer address string** of the datagram, as produced by Go's
  `net.UDPAddr.String()` (`tunnel_in_proxy_udp.go:125`): `ip:port`, IPv6 as `[ip]:port`, with
  `%zone` when applicable.
* Direction semantics:
  * **Entry → exit**: `Src` = remote UDP peer that sent to the entry's listener; `Payload` = datagram
    (`tunnel_in_proxy_udp.go:124-125`). The exit dials `hostPort` from the channel destination
    (`host:port/udp` with `/udp` stripped) **per distinct `Src`**, creating one connected UDP socket
    per `Src` (`tunnel_out_ssh_udp.go:62,138-154`).
  * **Exit → entry**: replies are encoded with the same `Src` the exit received for that flow
    (`tunnel_out_ssh_udp.go:124`); the entry maps it back to an observed peer and `WriteToUDP`s it.
    A `Src` the entry never saw is dropped (`tunnel_in_proxy_udp.go:155-161,194-210`).
* Limits (all env-tunable, same on both ends): max datagram `CHISEL_UDP_MAX_SIZE` default 9012
  (`tunnel_out_ssh_udp.go:30`, `tunnel_in_proxy_udp.go:49`); max flows `CHISEL_UDP_MAX_CONNS`
  default 100 (`:31` / `:52`); reply deadline / idle expiry `CHISEL_UDP_DEADLINE` default 15s
  (`:32` / `:51`). Over-cap flows become write-only (`tunnel_out_ssh_udp.go:70-76`).
* The channel is opened lazily on the first datagram and re-opened after SSH reconnect
  (`tunnel_in_proxy_udp.go:234-273`).

## 7. SOCKS5 over chisel

### 7.1 TCP CONNECT through `socks` remotes
The channel (extra data `socks`) carries a plain SOCKS5 stream served by `armon/go-socks5` on the
exit node (`tunnel_out_ssh.go:98-99,113-115`). The entry node does **not** blindly pipe the
application's socket. It terminates the SOCKS5 greeting itself for `udpsocks` listeners
(`socks_proxy.go:185-230`): offers only no-auth (`05 00`; else `05 FF`, `:197-203`), parses the
request, then on the channel replays a fixed greeting `05 01 00`, expects `05 00`, forwards the
original request header + address, and then pipes (`socks_proxy.go:260-277`). Plain `socks`
(non-`udpsocks`) remotes are byte-piped end to end from the application (`tunnel_in_proxy.go:149-153,158-183`).
Either way the observed bytes on the channel are a valid SOCKS5 CONNECT exchange with no-auth.

### 7.2 UDP ASSOCIATE through `udpsocks` remotes (chisel extension, not in upstream chisel ≤1.10)
* Channel destination `socks-udp-v1` (`socks.go:18-20`). A legacy exit would treat that as a TCP
  host with no port and reject/misbehave; hence the ready handshake.
* Exit → entry first bytes: `chisel-socks-udp-v1\n` (20 bytes) (`socks.go:24`,
  `tunnel_out_ssh.go:94-97`). The entry treats anything else, EOF, or silence beyond
  `CHISEL_DIAL_TIMEOUT` as unsupported and answers SOCKS reply code 7
  (`socks_proxy.go:279-288`).
* After the marker the channel carries **length-prefixed frames** in both directions
  (`socks.go:138-170`):
  ```
  u32 big-endian length N (1 <= N <= UDP_MAX_SIZE, capped at 65507)   // socks.go:149-152,159-160,172-181
  N bytes: a SOCKS5 UDP datagram: 00 00 00 | ATYP | ADDR | PORT(be16) | DATA   // socks.go:103-115
  ```
  Frame size 0 or > max is a fatal framing error (`socks.go:150-152`); writes are serialized
  (`:162-163`). ATYP 1 = IPv4(4), 4 = IPv6(16), 3 = domain (1 length byte, non-zero, then name);
  anything else is rejected (`socks.go:42-79`). Fragmentation (`FRAG != 0`) and port 0 are rejected
  (`socks.go:103-113`); malformed frames are skipped, not fatal (`socks_udp.go:56-59`).
* Entry → exit frames carry the application's destination in the header; the exit resolves
  domains locally, keeps one UDP socket per address family, tracks up to `UDP_MAX_CONNS` flows
  with `UDP_DEADLINE` idle expiry (`socks_udp.go:31-139`). Exit → entry frames carry the sender's
  IP:port in the header, rebuilt with `socksIPPort` (`socks_udp.go:180`, `socks.go:85-94`).
* The entry's UDP relay socket binds the **same address and port as the TCP listener**
  (`socks_proxy.go:46-48`) and is returned in the UDP ASSOCIATE reply (`socks_proxy.go:302-306`).
  Association lifetime = life of the SOCKS TCP control connection (`socks_proxy.go:348-351`).
* SOCKS reply codes used by the entry: 0 success, 1 failure, 2 denied (channel rejected as
  `Prohibited`), 7 command unsupported, 8 address type unsupported
  (`socks.go:26-32`, `socks_proxy.go:241-254`).

## 8. Keepalive

* Every SSH connection runs the keepalive loop only if `KeepAlive > 0` on that peer
  (`share/tunnel/tunnel.go:92-95`). Default is 25s on both client and server CLIs
  (`main.go:169,323`); `0` disables.
* Loop (`tunnel.go:189-213`): every `KeepAlive` tick, send a **global request** type `"ping"`,
  `want_reply = true`, empty payload (`tunnel.go:222`). The reply deadline is `CHISEL_PING_TIMEOUT`,
  default = the keepalive interval (`tunnel.go:191,228-233`). On timeout/error: close the SSH
  connection (`tunnel.go:206-212`).
* Responder (`share/tunnel/tunnel_out_ssh.go:18-27`): on `ping`, `Reply(true, "pong")`. Other
  unknown global requests are ignored **without a reply** (logged at debug, `:23-24`), so a peer
  that sends an unknown `want_reply` request would hang waiting.
* Initiator accepts an empty reply or exactly `pong`; any other non-empty payload →
  `strange ping response` (`tunnel.go:222-226`).
* Both peers handle `ping` because both run `handleSSHRequests` (`tunnel.go:97`). Note `config` is
  consumed from the same request channel by the server's handshake before it is handed to the
  tunnel (`server_handler.go:88`, `:181`).

## 9. Connection lifecycle and errors

* Client retry loop (`client/client_connect.go:20-75`): backoff min 1s, max 5m by default
  (`client.go:108-118`), unlimited retries (`main.go:324`), backoff reset after a connection that
  lasted > 5s (`client_connect.go:142`). Not protocol-affecting but relevant to conformance timing.
* Close: either peer closing the SSH connection ends the session. Server logs
  `Open (user=... addr=... remotes=...)` / `Close (...)` at info
  (`server_handler.go:156-157,197-198`).
* Reconnect: the client re-dials the WebSocket and repeats auth and `config` (no session resume).
  `BindSSH` panics on a double bind, so each tunnel instance has one live SSH connection at a time
  (`tunnel.go:86-88`).

### Error / reject strings (exact)
| Where | String | Cite |
|---|---|---|
| config reply (failure payload) | `expecting config request` | `server_handler.go:106` |
| | `invalid config` | `server_handler.go:111` |
| | `access to '<addr>' denied` | `server_handler.go:131` |
| | `Reverse port forwarding not enabled on server` | `server_handler.go:138` |
| | `Server cannot listen on <local=>remote>` | `server_handler.go:143` |
| channel reject (`Prohibited`) | `Denied outbound connection` | `tunnel_out_ssh.go:38` |
| | `SOCKS5 is not enabled` | `tunnel_out_ssh.go:52` |
| | `access denied` | `tunnel_out_ssh.go:62` |
| channel reject (`ConnectionFailed`) | Go dial error text, e.g. `dial tcp 127.0.0.1:1: connect: connection refused` | `tunnel_out_ssh.go:74` |
| SSH auth failure (server error) | `invalid authentication for username: <user>` | `server.go:210` |
| client-side fingerprint | `Invalid fingerprint (<base64 sha256>)` | `client.go:230,249` |
| HTTP | `OK\n` (`/health`), build version (`/version`), `Not found` (404) | `server_handler.go:40,43,47-48` |

Dial errors are Go `net` error strings; conformance tests should match on category, not on text.

## Gotchas

1. **Version strings are not `SSH-2.0-…`.** They are `SSH-chisel-v3-client` / `SSH-chisel-v3-server`
   and are part of the KEX hash (§3.1). Most SSH libraries (russh, thrussh, libssh) hard-code or
   validate `SSH-2.0-` and need a way to override the identification string.
2. **`REQUEST_FAILURE` carries data** (§4.3). Standard SSH stacks drop it.
3. **Exit node dials TCP before accepting the channel** (§5.3 step 4), so a dial failure is a
   `CHANNEL_OPEN_FAILURE(ConnectionFailed, <err>)`, not an accepted-then-closed channel. UDP and
   SOCKS channels are accepted unconditionally.
4. **Subprotocol enforcement is server-side only.** The server does not echo `Sec-WebSocket-Protocol`
   (`upgrader.Upgrade(w, req, nil)`, `server_handler.go:55`, with `Upgrader.Subprotocols` unset so
   gorilla selects none, `gorilla/websocket/server.go:101-103,161` **(dep)**), and the Go client
   does not require one back (`Dialer` only sends the request header, `gorilla/websocket/client.go:215-216`
   **(dep)**). A port's client must not
   insist on an echoed subprotocol; a port's server may echo it harmlessly to browsers/proxies but
   need not.
5. **The UDP channel comment is stale.** `tunnel_in_proxy_udp.go:246-247` says the destination is
   "just udp", but the code sends `Remote() + "/udp"` = `host:port/udp` (`:248`). The exit uses the
   `host:port` (`tunnel_out_ssh.go:44-45,62`). The code, not the comment, is the contract.
6. **gob state is per channel direction** (§6.1). Don't flush/reset per packet.
7. **`udpsocks` / `socks-udp-v1`** (§7.2) exists in this repo's reference implementation
   (`share/tunnel/socks*.go`), so the port must implement it to be wire compatible with this Go.
   I did not compare against upstream jpillora/chisel releases, so do not assume other chisel
   builds support it; a peer without it rejects or mishandles the `socks-udp-v1` channel (§7.2).
8. **User ACL uses `UserAddr()`**, which for a forward remote is the *remote* `host:port`, for
   reverse is `R:<local-host>:<local-port>`, and for socks/udpsocks is the literal `socks`
   (`remote.go:243-251`); the same address strings are re-checked per channel on the exit node
   (`tunnel_out_ssh.go:57`), where the ACL for a UDP forward sees `host:port` (the `/udp` suffix is
   stripped by `L4Proto` first, `:44`).
9. **Client-side `Outbound` is false unless a reverse remote exists**, so a server cannot open
   channels into a client that did not ask for reverse (`client/client.go:196-201`,
   `tunnel_out_ssh.go:36-40`).
10. **Message sizing:** keep WebSocket binary messages ≤ 512 KiB (default read limit, §2.5); the Go
    SSH library caps a transport packet at ~256 KiB, so ordinary SSH packet sizes are fine.

## Verification notes

* All `file:line` citations are against the repo root tree as of this commit. Dependency citations
  are against `golang.org/x/crypto@v0.55.0` and `gorilla/websocket@v1.5.3` (`go.mod:10,16`).
* The JSON example in §4.1 and the gob bytes in §6.1 were produced by running the actual Go
  `settings.EncodeConfig` and a struct-identical `encoding/gob` probe (not hand-written).
* Not covered here (out of this bead's scope): CLI flag semantics, logging format, authfile hot
  reload, the `--backend` proxy's full HTTP behaviour, and Windows-specific code paths.
