# Resource limits of a peer's requests (crs-wwxa.9)

Every resource one peer can make the other side allocate: its bound, the setting that
changes the bound, and the test that hits it. "Server" is a `chisel server` (or the
`chisel-rs-server` library), "client" a client. A **gap** has a bead; nothing here is a
silent omission. Go chisel has no bound in a row marked *Go: none*; chisel-rs adds one only
where the table says so.

## Inventory

| Resource | Driven by | Bound | Setting | Test | Status |
|---|---|---|---|---|---|
| Connections before login (socket + task) | any host | time only: the TLS handshake and request head must finish in 30 s; then the `config` request in 10 s. Number: none (*Go: none*) | `CHISEL_HEAD_TIMEOUT` (new), `CHISEL_CONFIG_TIMEOUT` | `session::tests::a_connection_that_never_sends_its_head_is_closed`, `connection_without_config_is_closed_after_the_config_timeout` | time bounded; count is a gap: crs-ckl0 |
| Request head | any host | 64 KiB (`MAX_HEAD`), refused beyond | none | `http::tests::an_oversized_head_is_refused`, `tunnel/tests/ws.rs` `oversized_answer_head_fails` | bounded |
| WebSocket frame or message read | a peer | 256 KiB (`MAX_INCOMING`; the writer sends at most 64 KiB; SSH packets are at most 32 KiB). Was tungstenite's 16 MiB frame, 64 MiB message | none | `ws::tests::an_oversized_incoming_frame_is_refused` | fixed in this change |
| Failed logins on one connection | a client | 10 attempts (russh `max_auth_attempts`), each waiting 10 ms | none | russh's own; the 10 ms wait: `go_clients_opening_none_attempt_is_refused_without_delay` | bounded; many connections are the row above |
| Idle SSH session | a client | closed after 600 s without traffic (russh `inactivity_timeout`); `--keepalive` pings end a dead peer sooner | `--keepalive`, `CHISEL_PING_TIMEOUT` | `TestServerClosesSessionOnPingTimeout` (conformance) | bounded |
| SSH channels per session (`chisel` TCP, `vpn-tcp`, mapping conns) | a client | none per session (*Go: none*); each holds a socket and up to a 2 MiB SSH window; a failed or slow dial is bounded by 30 s | `CHISEL_DIAL_TIMEOUT` | none for the count | **gap**: crs-0h08 |
| Dial wait of one channel | a client | 30 s | `CHISEL_DIAL_TIMEOUT` | `TestSlowDialTimeoutDefaultIs30s` (conformance, default) | bounded |
| UDP flows on a `chisel` UDP channel, reverse UDP listener or `socks` UDP association | a client, a remote host | 100 flows per channel; the oldest is evicted (listen side) or the new one gets no replies (handle side) | `CHISEL_UDP_MAX_CONNS` | `udp_forwarding.rs` `handle_forwards_no_replies_for_flows_beyond_max_conns`, `listen_evicts_the_oldest_peer_beyond_max_conns`, `TestSocksUDPAssociationLimit` (conformance) | bounded |
| UDP datagram size and read buffer | a peer | 9012 bytes; a larger datagram is dropped | `CHISEL_UDP_MAX_SIZE` | `an_oversized_datagram_is_dropped_and_the_flow_goes_on`, `TestSocksUDPPacketSizeLimit` | bounded |
| UDP flow idle time | a peer | 15 s without a datagram closes it | `CHISEL_UDP_DEADLINE` | `udp_forwarding.rs` deadline tests | bounded |
| VPN UDP flows per session (`vpn-udp@D`) | a client | `CHISEL_UDP_MAX_CONNS` per session, refused with a resource-shortage open failure | `CHISEL_UDP_MAX_CONNS` | `session::tests::vpn` (`max_conns: 1`) | bounded |
| VPN UDP replies waiting for the channel | a destination host | 64 datagrams per flow, then dropped, never waited for | none | none for the queue filling | bounded; test missing: crs-rw92 |
| VPN packet channels per session | a client | one; a second open is refused | none | `packets_flow_between_client_and_egress` (second open fails) | bounded |
| VPN packet size and queues | a client | frames up to the setup's MTU (default 1400); the egress queue is 64 packets (replies 64), then dropped | the setup's `mtu` | `a_full_egress_queue_drops_packets`, `DatagramReader` `an_oversized_datagram_is_skipped` | bounded |
| ICMP sockets per packet channel | a client | 64 pings in flight (one socket per client address, destination and identifier); idle 30 s | none | `icmp::tests::a_packet_channel_holds_at_most_max_pings` (new) | bounded; was untested |
| Dynamic mappings per identity | a client | `max` of its identity's policy, 1 to 256 | identities file | `an_identitys_max_spans_its_sessions` | bounded |
| Dynamic mappings, all sessions | clients | 1024 | `--mappings-max` | `the_server_max_caps_all_mappings` | bounded |
| Mapping adds, removes, lists | a client | a token bucket per identity (adds and removes at its rate; lists at `LIST_RATE`) | identities file | `adds_and_removes_are_rate_limited` | bounded |
| Live connections of one mapping | a remote host | the smallest `conns` of the rules that allow it; with no `conns` in any rule, none | identities file (`conns`) | `a_rules_conns_caps_a_mappings_live_connections` | bounded only if the rule says; default is a gap: crs-fnfd |
| Mapping removal drains | a client | a removal today closes its connections at once and starts no task; the drain of crs-5xdo (not yet on `dev`) adds one task per draining removal, bounded by the removal rate above and by its own deadline | the removal's `Drain` | crs-5xdo's tests | bounded now; re-check when crs-5xdo lands |
| Mapping request and reply size | a client | 4096 bytes (`MAX_PAYLOAD`) | none | `core/tests/mapping_wire.rs` (`MAX_PAYLOAD + 1`) | bounded |
| DNS queries (client VPN, the server's resolver grant) | local programs of the client | one flow per lookup, 5 s each; responses read at most 4096 bytes. The server never resolves names for a client | none | `dns::tests::lookup_asks_the_resolver_over_the_flow` | bounded; client-local |
| Proxy connections (client VPN `--vpn-socks`, `--vpn-http`) | local programs | the proxies listen on the address the user chose (loopback by default); head 16 KiB; SOCKS UDP flows `CHISEL_UDP_MAX_CONNS` | `--vpn-socks`, `--vpn-http`, `CHISEL_UDP_*` | `the_http_proxy_*`, `the_socks_proxy_*` | bounded by the local trust boundary |
| Chain hops | the operator | at most 16 | none | `a_chain_has_at_most_sixteen_jump_hops` | bounded |
| Log lines | a peer | no rate bound: failed logins, denied channels and refused mappings log at info (*Go: none*) | `-v` adds more | none | **gap**: crs-90yg |

## How to read the gaps

- crs-0h08, crs-ckl0, crs-fnfd and crs-90yg are gaps that nothing bounds today: counts, and the log rate, the same as in Go
  chisel for the first two. They are separate beads because each needs a setting and a
  decision on its default; none is a small fix.
- Time bounds are the cheap half of every one of these: a silent peer costs nothing after
  `CHISEL_HEAD_TIMEOUT`, `CHISEL_CONFIG_TIMEOUT`, the SSH inactivity timeout or the ping
  timeout.

## Review notes

- This change added `CHISEL_HEAD_TIMEOUT` (default 30 s; Go has no such limit) and the
  256 KiB incoming WebSocket bound, each with a failing test first, and the ICMP bound's
  missing test. `docs/behaviour.md` B-199 records the head timeout.
- Not reviewed here: russh's own bounds beyond the settings the server sets (window 2 MiB,
  packet 32 KiB, channel buffer 100, 10 authentication attempts, 600 s inactivity).
