# Behaviour catalogue

Every observable behaviour of the Go reference (`upstream/chisel/`; the `file:line` paths below are relative to it), one row per item, each mapped to
the conformance test(s) in `conformance/*_test.go` that cover it, or **UNCOVERED**. The last column
says whether the Rust port (the workspace at the repo root) implements it today. The wire format lives in
[protocol.md](protocol.md); this file covers what an operator or script can observe: flags,
environment, help/version/exit codes, endpoints, log lines and process behaviour.

How the columns were filled:

* **Go source**: `file:line` in the reference. Help text and flag tags live in `main.go`,
  `server/server.go`, `server/server_listen.go` and `client/client.go`. CLI parsing is the
  `jpillora/opts` library (`main.go:61-88`); its output was also checked by running the built
  binary.
* **Conformance**: test function names in `conformance/*_test.go`. A test that only passes
  incidentally (e.g. every test uses `--port`) is not listed.
* **Rust today**: ✅ implemented and expected to pass (`conformance/expectations/rust-*.txt` or a
  `crates/cli/tests/cli.rs` test); ⚠️ partly implemented or deviating; ❌ absent. Refreshed
  2026-12-02, when every conformance test passed in all four combos: a row's Rust claim is
  "✅ per expectations" wherever its listed tests are in the expectations files, and any caveat
  after it was checked against the debug binary or the source.
* The four expectation files (`go-go`, `rust-go`, `go-rust`, `rust-rust`, written client-server)
  list the same tests (the README's Status section has the count, generated from them). So
  "✅ per expectations" means all four combos unless said otherwise.

Legend for the harness: `srv.Via(args…)` starts a client with extra flags; `StartServerEnv` /
`StartClientEnv` pass environment variables.

## 1. Command line, help, version, exit codes

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-001 | `chisel --version` / `-v` prints the bare build version plus newline to **stdout**, exit 0. Only recognised before the first non-dash argument. | `main.go:45-48,104-114` | `TestVersionFlagPrintsBareVersion` | ✅ `cli.rs::version_flags_print_bare_build_version_like_go` |
| B-002 | Build version is `0.0.0-src` unless stamped by ldflags; falls back to the Go module version (`v` stripped) when built with `go install pkg@version`. | `share/version.go:24-36` | n/a (build-time stamping; not observable black-box. Bare-version shape: `TestVersionFlagPrintsBareVersion`) | ✅ `CHISEL_BUILD_VERSION` at compile time; otherwise the crate version for a packaged crate (`cargo install chisel-rs`, the `go install pkg@version` analogue), else `0.0.0-src` (`core/build.rs`, `core/src/build_version.rs`) |
| B-003 | `chisel server --version` is not a version request (only the root flag is); it fails with usage on stderr, exit 1 (verified by running the binary). | `main.go:45,104-114` | `TestVersionFlagOnlyAtRoot` | ✅ per expectations |
| B-004 | `chisel`, `--help`, `-h`, `-help`, `--h` print the root help to **stdout** (no trailing error) and exit **0**. Help lists `--version, -v`, `--help, -h`, commands `client` and `server`, a `Version:` line `<build> (<go runtime>)` and `Read more: https://github.com/jpillora/chisel`. | `main.go:41-44,52-55,90-102,27-28` | `TestRootHelpFlags`, `TestRootHelpVariants`, `TestRootHelpFooter` | ✅ per expectations (bare `chisel` exits 0 with the help on stdout) |
| B-005 | `chisel server --help` / `client --help` print command help (usage, flags, `Signals:` block, client also the `<remote>` syntax block) to stdout, exit 0. | `main.go:41-44,71-88,126-133,236-310` | `TestCommandHelp`, `TestCommandHelpText` | ✅ per expectations |
| B-006 | Server usage line is `chisel server [options]`; client usage line is `chisel client [options] <server> <remote> [remote] ...`. | opts-derived (`main.go:71-88`, `client/client.go:40,42`) | `TestCommandHelp` | ✅ `override_usage` (`server/src/lib.rs:9`, `client/src/lib.rs:18`) |
| B-007 | Unknown command (`chisel bogus`, `chisel version`) prints root help plus an `Error:` block to **stderr**, exit **1**. | `main.go:49-50` | `TestUnknownCommandExitsOne` | ✅ help + `Error:` on stderr, exit 1 (`cli.rs::usage_errors_exit_one_with_help_and_error_on_stderr`) |
| B-008 | Any parse error (unknown flag, missing `<server>` or `<remote>`) prints the selected command's help plus `Error:` to **stderr**, exit **1**. | `main.go:49-50` | `TestParseErrorsFail`, `TestParseErrorsExitOne` | ✅ exit 1, help + `Error:` (none for missing positionals, like Go), `cli.rs::usage_errors_exit_one_with_help_and_error_on_stderr` |
| B-009 | A runtime error returned from `Run` is logged with `log.Fatal` (timestamped, no component prefix) and exits **1**. | `main.go:56-58` | `TestServerInvalidAuthStringIsFatal`, `TestServerMissingAuthFileIsFatal`, `TestTLSServerMissingCertFileIsFatal`, `TestTLSServerMissingCAIsFatal`, `TestTLSClientCertWithoutKeyIsFatal`, `TestTLSClientMissingCAFileIsFatal`, `TestTLSClientInvalidCAPEMIsFatal`, `TestClientGivesUpAfterMaxRetryCount` (non-zero exit) | ✅ per expectations (`cli/src/main.rs:30-37`) |
| B-010 | Short flags: only `-p` (server `--port`) and `-v` (`--verbose`, both commands; root `--version`) and `-h`. Every other flag is long-only (`short=-`). | `main.go:158-164,313-319`, `client/client.go:46` | `TestShortFlags` | ✅ `cli.rs::short_flags_parse` |
| B-011 | Single-dash long forms are accepted as well as double-dash (`chisel server -port 18999` listens; verified by running the binary). | opts library; help variants at `main.go:90-97` | `TestSingleDashLongFlags` | ✅ per expectations |
| B-012 | A flag that takes a value takes the next argument as its value even when it starts with a dash, e.g. a negative number (`--max-retry-count -10`, `-key -10`). Only bool flags never consume the next argument. | opts `parse.go:81` (`parseFlags`: a non-bool flag takes `args[i+1]`) | `TestFlagValuesThatStartWithADash` | ✅ per expectations |

## 2. Server flags and environment

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-020 | `--host` (long only) defaults to `$HOST`, then `0.0.0.0`. Empty value counts as unset. | `main.go:158,186-191` | `TestServerHostFromEnvironment`, `TestServerHostFlagBeatsEnvironment`, `TestServerEmptyHostEnvironmentIsUnset` | ✅ `server/src/lib.rs:74-84` |
| B-021 | `--port`/`-p` defaults to `$PORT`, then `8080`. | `main.go:159,192-197` | `TestServerPortFromEnvironment`, `TestServerPortFlagBeatsEnvironment`, `TestSlowServerDefaultPortIs8080` (slow lane: default 8080, a fixed port, serialised across combos) | ✅ `server/src/lib.rs:74-84` |
| B-022 | Listen address is `host + ":" + port`; a bad port (e.g. `99999`) fails after logging the fingerprint, with `listen tcp: address 99999: invalid port`, exit 1. | `server/server_listen.go:46-49` | `TestServerInvalidPortIsFatal`, `TestServerInvalidPortExitsOneAfterFingerprint` | ✅ per expectations |
| B-023 | `--keygen <path>`: write a new `ck-` chisel key to `path` with mode 0600, exit 0, **without starting the server**. `-` writes to stdout (no newline). Runs before every env fallback, so `$CHISEL_KEY` never seeds it. With `--key S` the output is deterministic for seed `S`. | `main.go:160,177-179`, `share/ccrypto/keys.go:18-29` | `TestKeygenWritesKeyFileMode0600`, `TestKeygenStdoutSeededIsDeterministic`, `TestKeygenIgnoresChiselKeyEnvironment` | ✅ `cli.rs::keygen_to_stdout_prints_seeded_ck_key_without_newline`, `keygen_ignores_chisel_key_env_like_go`, `keygen_to_file_writes_key_with_mode_0600` |
| B-024 | `--key` is deprecated; when the **flag** is set (not `$CHISEL_KEY`: the check at `main.go:181` runs before the env fallback), the server logs two lines: ``Option `--key` is deprecated…`` and ``Please use `chisel server --keygen /file/path`…``. Not prefixed with `server:`. | `main.go:181-184` | `TestServerKeyFlagLogsDeprecation`, `TestServerKeyEnvironmentDoesNotWarn` | ✅ per expectations |
| B-025 | `--backend` (alias `--proxy`): reverse-proxy ordinary HTTP requests to another server. Value must parse as a URL with a host or startup fails: `server: Missing protocol (<url>)`. Logs `server: Reverse proxy enabled` at start. Request `Host`/scheme are rewritten to the backend, path kept. | `server/server.go:30,121-138,167-169`, `main.go:162,225` | `TestBackendProxiesPlainHTTP`, `TestBackendShadowsHealthAndVersion`, `TestBackendDoesNotBreakTunnels`, `TestBackendLogsReverseProxyEnabled`, `TestBackendWithoutHostIsFatal` | ✅ per expectations |
| B-026 | `--socks5` enables the server's internal SOCKS5 exit; without it a `socks` remote's channel is refused. | `server/server.go:31`, `server/server_handler.go:162` | `TestSocksDisabledWithoutFlag`, `TestSocksEndToEnd`, `TestSocksForwardNoAuth` | ✅ per expectations |
| B-027 | `--reverse` allows `R:` remotes. Logs `server: Reverse tunnelling enabled` at startup. Without it a reverse request is rejected with `Reverse port forwarding not enabled on server`. | `server/server.go:32,139-142`, `server/server_handler.go:136-140` | `TestReverse`, `TestMultipleRemotesMixedDirections`, `TestReverseListenerReleasedOnDisconnect`, `TestSocksReverse`, `TestReverseRejectedWithoutFlag`, `TestServerReverseLogsEnabled` | ✅ per expectations (`server/src/lib.rs:187`) |
| B-028 | `--keepalive` (default `25s`, `0s` disables, needs a unit). Sets the ping interval for server sessions. | `main.go:169`, `server/server.go:33`, `server/server_handler.go:164`, `share/tunnel/tunnel.go:187-234` | `TestServerKeepaliveNeedsUnit` (flag units), `TestServerSendsKeepalivePings`, `TestServerKeepaliveZeroSendsNoPings` (raw SSH peer counts pings), `TestSlowServerDefaultKeepaliveIs25s` (slow lane: no ping in 20s, one by 30s) | ✅ server pings configured sessions every `--keepalive` (`server/src/session.rs` `keep_alive`, `core/src/keepalive.rs`); answers client pings with `pong` |
| B-029 | `--pid` writes the process id (decimal, no newline) to `chisel.pid` in the working directory, mode 0644, before serving. Same flag on the client. | `main.go:135-138,163,212-216,318,356-360` | `TestServerPidFile`, `TestClientPidFile` | ✅ per expectations (`core/src/pid.rs`) |
| B-030 | `--verbose`/`-v` sets debug logging (`Debug=true`); also wraps the HTTP handler in a request logger (jpillora/requestlog, `TrustProxy`): one stdout line per request once answered, `<2006/01/02 15:04:05.000> <METHOD> <path> <code> <duration without fraction>[ <size>][ (<ip>)]`, path without query, size as sizestr and only when the body is non-empty, ip from `X-Forwarded-For` (first public address) or `X-Real-Ip`, never localhost; a chisel session logs `GET / 200 <duration>` when it ends. Without it only info lines print. | `main.go:164,211`, `server/server.go:175-179`; requestlog `wrap.go`, `writer.go`; realip `realip.go` | `TestServerVerboseLogsDebugLines`, `TestServerQuietOmitsDebugLines`, `TestServerVerboseLogsHTTPRequests`, `TestServerVerboseLogsTheForwardedClientIP`, `TestServerVerboseLogsBackendRequests`, `TestServerVerboseLogsUpgrades`, `TestServerVerboseLogsBadGateway`, `TestServerQuietLogsNoHTTPRequests` | ✅ per expectations |
| B-031 | Environment fallbacks are applied **after** `--keygen`: `HOST`, `PORT`, `CHISEL_KEY_FILE` (when `--keyfile` empty), `CHISEL_KEY` (when `--key` empty), `AUTH`. Flags always beat env. | `main.go:186-206` | `TestChiselKeyEnvironmentVariable`, `TestChiselKeyEnvironmentVariableConsistency`, `TestChiselKeyFlagOverridesEnvironment`, `TestAuthFromEnvironment`, `TestServerHostFromEnvironment`, `TestServerPortFromEnvironment`, `TestServerKeyFileFromEnvironment`, `TestKeygenIgnoresChiselKeyEnvironment` | ✅ `AUTH`, `CHISEL_KEY`; `HOST`/`PORT`/`CHISEL_KEY_FILE` ✅ in code (`server/src/lib.rs:12,15`, `core/src/keys.rs:288`) |

## 3. Client flags and environment

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-040 | Positional args: `<server>` then one or more `<remote>`; `min=1` remote. | `client/client.go:40,42` | all client tests | ✅ |
| B-041 | `<server>` without an `http` prefix gets `http://`; `http`→`ws`, `https`→`wss`; missing port becomes `:80` (ws) or `:443` (wss). Logs `client: Connecting to <ws-url>` (`" via <proxy>"` appended with `--proxy`). | `client/client.go:76-92`, `client/client.go:260-264` | `TestClientConnectingLogNormalisesServerURL`, `TestClientConnectingLogViaProxy`; every client test; `TestTLS*` for wss | ✅ per expectations (`client/src/server_url.rs`) |
| B-042 | `--auth user:pass`, default `$AUTH`. A non-empty value without `:` fails: `invalid auth string, expected <user>:<pass>`. Empty auth sends user `""`. | `client/client.go:35,184-187`, `main.go:337-339` | `TestAuth`, `TestAuthFromEnvironment`, `TestAuthWrongPasswordRejected`, `TestAuthWrongPasswordLogsHandshakeFailed` (`Connection error: ssh: handshake failed: ssh: unable to authenticate, attempted methods [none password], no supported methods remain`), `TestAuthMissingCredentialsRejected`, `TestAuthUnknownUserRejected`, `TestClientInvalidAuthStringIsFatal` | ✅ `client/src/lib.rs:30,186` |
| B-043 | `--fingerprint`: see §4. | `client/client.go:34,216-252` | §4 | ✅ |
| B-044 | `--keepalive` default `25s`; client sends SSH pings at that interval, `0s` disables. | `main.go:323`, `share/tunnel/tunnel.go:187-234` | `TestClientKeepaliveNeedsUnit` (flag units), `TestKeepAliveReconnectsAfterDeadLink` (client pings detect a frozen link and reconnect), `TestClientSendsKeepalivePings` and `TestClientKeepaliveZeroSendsNoPings` (fake server peer counts client pings), `TestSlowClientDefaultKeepaliveIs25s` (slow lane) | ✅ client pings after the config handshake (`client/src/connect.rs` `keep_alive`), closing and reconnecting on a failed or late reply |
| B-045 | `--max-retry-count` (default `-1` = unlimited). `0` means no retry. After `N` failed attempts the client logs `client: Give up`, then `log.Fatal`s `connection attempts exhausted`, exit 1. | `main.go:324`, `client/client_connect.go:57-63` | `TestClientGivesUpAfterMaxRetryCount`, `TestClientExitsWhenServerDropsAndRetriesExhausted` | ✅ per expectations |
| B-046 | `--min-retry-interval` (default/≤0 → 1s), `--max-retry-interval` (default/≤0 → 5m); if max<min, logs `max-retry-interval (X) raised to min-retry-interval (Y)` and clamps. | `client/client.go:106-118` | `TestClientReconnectsAfterServerRestart` (custom intervals), `TestClientRetryIntervalClampLogged`, `TestClientBackoffGrowsAndIsCapped`, `TestClientBackoffMaxBelowMinIsClamped`, `TestClientBackoffDelaysAreActuallyWaited` (delays lie in the min..max window and are really waited, measured with `Proc.LogTimes`). `TestClientDefaultMinRetryIntervalIsOneSecond` (first delays 1s, 2s), `TestClientDefaultMaxRetryIntervalIsFiveMinutes` (the 5m default shows in the clamp log when `--min-retry-interval` exceeds it; reaching the cap by waiting would take ~8.5 min, so it is proved this way) | ✅ per expectations (`client/src/retry.rs`) |
| B-047 | `--proxy` takes `http://[user:pass@]host:port` (CONNECT) or `socks://`, `socks5://`, `socks5h://` (all resolve DNS at the proxy). Other `socks*` schemes error: `unsupported socks proxy type: …`. Invalid URL: `Invalid proxy URL (…)`. Any other scheme, `https://` included (TLS to the proxy), is a connection error `proxy: unknown scheme: <scheme>` (gorilla `proxy_FromURL`, `x_net_proxy.go:237`): Go has no https proxy support. | `client/client.go:41,176-182,280-310` | `TestViaHTTPConnectProxy`, `TestViaSocks5Proxy`, `TestViaHTTPConnectProxyWithCredentials`, `TestViaHTTPConnectProxyWrongCredentialsFails`, `TestViaSocks5ProxyWithCredentials`, `TestViaSocks5ProxyWrongCredentialsFails`, `TestViaSocksSchemeAliases`, `TestClientInvalidProxyURLIsFatal`, `TestClientUnsupportedSocksProxySchemeFails`, `TestClientHTTPSProxySchemeIsUnknown` | ✅ per expectations |
| B-048 | `--header "Name: Value"` (repeatable): split at first `:`, value trimmed, set on the upgrade request. Missing `:` fails: `Invalid header (<arg>). Should be in the format "HeaderName: HeaderContent"`. | `main.go:225-234,331-335` | `TestClientHeadersAreSent`, `TestClientInvalidHeaderIsFatal` | ✅ per expectations |
| B-049 | `--hostname H` sets the `Host` header **and** TLS server name; `--sni S` overrides only the TLS server name (wins over `--hostname`). | `main.go:340-348` | `TestClientHostnameSetsHostHeader`, `TestClientHostnameAndSNIOverrides`, `TestTLSSNIOverrideVerifiesAgainstCA`, `TestTLSHostnameVerifiesAgainstCA`, `TestTLSSNIWinsOverHostname`, `TestTLSWrongSNIRejected`, `TestTLSSkipVerifyIgnoresSNIMismatch` | ✅ per expectations |
| B-050 | `--verbose`/`-v` sets debug logging on the client. | `main.go:355`, `client/client.go:46` | `TestClientVerboseLogsDebugLines`, `TestClientQuietOmitsDebugLines` | ✅ per expectations |
| B-051 | `--tls-skip-verify`, `--tls-ca`, `--tls-cert`, `--tls-key`: see §6. | `client/client.go:51-54` | §6 | ✅ |
| B-052 | Remote validation at startup: each remote must decode (`Failed to decode remote '<s>': <reason>`), only one `stdio` (`Only one stdio is allowed`), and every non-reverse non-stdio remote's local port must be bindable (`Client cannot listen on <remote>`). | `client/client.go:152-175` | `TestClientRemoteValidation`, `TestClientDuplicateLocalPortFails`, `TestClientCannotListenIsFatalBeforeConnecting` | ✅ per expectations |
| B-053 | `AUTH` is the only client env var read in `main`; `CHISEL_*` tuning vars are in §10. There is **no** `CHISEL_AUTH`, `CHISEL_SERVER` or `CHISEL_FINGERPRINT`. | `main.go:337-339`, `share/settings/env.go:11-13` | `TestAuthFromEnvironment` | ✅ |
| B-054 | The client answers the server's keepalive `ping` global request with success and payload `pong`. The Go server accepts an empty reply too (`keepAlivePing`), so this is wire fidelity, seen only by a fake server peer. | `share/tunnel/tunnel_out_ssh.go:18-27`, `share/tunnel/tunnel.go:216-232` | `TestClientAnswersServerPingWithPong` | ✅ per expectations |

## 4. Keys and fingerprints

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-060 | No `--key`/`--keyfile`/env: a fresh random ECDSA P-256 key every run (different fingerprint each time). | `server/server.go:100-106`, `share/ccrypto/keys_helpers.go:45-48` | `TestNoKeyGeneratesRandomFingerprint` | ✅ per expectations |
| B-061 | `--key S` / `$CHISEL_KEY=S`: deterministic key from seed `S`; same seed → same fingerprint, different seeds differ. | `share/ccrypto/keys_helpers.go:49`, `main.go:201-203` | `TestChiselKeyEnvironmentVariable`, `TestChiselKeyEnvironmentVariableConsistency`, `TestChiselKeyDifferentKeysDifferentFingerprints` | ✅ |
| B-062 | `--key` beats `$CHISEL_KEY`. | `main.go:201-203` | `TestChiselKeyFlagOverridesEnvironment` | ✅ |
| B-063 | `--keyfile P` / `$CHISEL_KEY_FILE`: PEM file; also accepts the inline `ck-…` string; when set `--key` is ignored. Unreadable: `server: Failed to read key file <p>: <err>`; bad `ck-`: `server: Invalid chisel key: <err>`; bad PEM: `server: Failed to parse key: <err>`. | `server/server.go:81-111`, `main.go:198-200` | `TestFingerprintMatchingKeyFile`, `TestServerKeyFileFromEnvironment`, `TestServerKeyFileAcceptsInlineKey`, `TestServerKeyFileErrorsAreFatal`, `TestServerKeyFileAcceptsPKCS8Ed25519` | ✅ `core/src/keys.rs:278-289`; error strings unverified |
| B-064 | Server logs `server: Fingerprint <base64 sha256>` at startup (44 chars, trailing `=`). | `server/server.go:163`, `share/ccrypto/keys.go:32-35` | `TestFingerprintMatching` etc. (via `Server.Fingerprint`) | ✅ |
| B-065 | Client `--fingerprint` SHA256: mismatch fails with `Invalid fingerprint (<got>)`, no connection. Match logs `client: Fingerprint <fp>`. | `client/client.go:216-235` | `TestFingerprintMatching`, `TestFingerprintMismatch`, `TestFingerprintMismatchLogsHandshakeFailed` (`Connection error: ssh: handshake failed: Invalid fingerprint (…)`), `TestFingerprintMatchingKeyFile` | ✅ per expectations |
| B-066 | Legacy MD5 colon fingerprint (16 octets) still accepted and logs `Specified deprecated MD5 fingerprint (<x>), please update to the new SHA256 fingerprint: <y>`. Truncated prefix rejected. A value that is neither base64 nor MD5 form fails (`Error decoding fingerprint: …`). | `client/client.go:222-252` | `TestFingerprintLegacyMD5Matching`, `TestFingerprintLegacyMD5Mismatch`, `TestFingerprintLegacyMD5TruncatedRejected`, `TestFingerprintLegacyMD5DeprecationLogged`, `TestFingerprintLegacyMD5MismatchReportsServerMD5` | ✅ per expectations |

## 5. Authentication and authorisation

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-070 | No `--auth`/`--authfile`/`$AUTH`: server allows everyone. | `server/server.go:199-203` | `TestBase`, `TestSmokeLocalTCPForward` | ✅ |
| B-071 | `--auth user:pass` (default `$AUTH`) defines one user with full access. Without a `:` startup fails: `server: invalid auth string, expected <user>:<pass>`. The `--auth` user is pinned: authfile reloads can't drop it, and it wins a name clash. | `main.go:204-206`, `server/server.go:64-72`, `share/settings/users.go:83-88,99-100` | `TestAuth`, `TestAuthFromEnvironment`, `TestServerInvalidAuthStringIsFatal`, `TestACLAuthUserHasFullAccess`, `TestAuthFileReloadKeepsAuthUser` (pinning), `TestAuthFlagWinsNameClashWithAuthFile` | ✅ |
| B-072 | `--authfile P`: JSON object `{"user:pass": ["regex", …]}`. Missing file: `Failed to read auth file: <p>, error: …`; bad JSON: `Invalid JSON: …`; entry without `:`: `Invalid user:pass string`; bad regex: `Invalid address regex`. Logs `users: Loading configuration file <p>`. | `share/settings/users.go:98-109,174-217` | `TestAuthFile`, `TestServerMissingAuthFileIsFatal`, `TestAuthFileLoadErrors` (bad JSON/entry/regex), `TestAuthFileLoadingIsLogged` | ✅ load, error strings and Loading line |
| B-073 | Address patterns are unanchored regexes (Go RE2 syntax); `""` and `"*"` both mean allow-all. Unanchored pattern logs `authfile: pattern %q (user %s) is unanchored…` at info. | `share/settings/users.go:195-210` | `TestSocksRemoteConfigACL`, `TestACLEmptyAndStarPatternsAllowAll`, `TestACLEmptyListGrantsNothing`, `TestACLUnanchoredPatternSemantics`, `TestACLUnanchoredPatternWarns` | ✅ per expectations (`server/src/users.rs:153`) |
| B-074 | The authfile is watched and reloaded (debounced 100 ms, parent-directory watch, symlink-swap detection, 1 s reconcile); reloads apply to new connections **and** new channels of connected clients. Failure keeps the old set and logs `Failed to reload the users configuration: …`. | `share/settings/users.go:111-172` | `TestAuthFileReloadAddUser`, `TestAuthFileReloadRemoveUser`, `TestAuthFileReloadChangePassword`, `TestAuthFileReloadChangesPatternsForConnectedClient`, `TestAuthFileReloadRemovedUserLosesNewChannels`, `TestAuthFileReloadRenameOver`, `TestAuthFileReloadSymlinkSwap`, `TestAuthFileReloadInvalidKeepsUsers`, `TestAuthFileReloadKeepsAuthUser` | ✅ per expectations |
| B-075 | Bad password / unknown user: the server logs `server: Login failed for user "<u>" (<addr>)` at info, client logs `client: Authentication failed` and never `Connected`; client retries per B-045. | `server/server.go:207-211`, `client/client_connect.go:112-119` | `TestAuthWrongPasswordRejected`, `TestAuthUnknownUserRejected`, `TestAuthMissingCredentialsRejected` (log text in the helper `assertAuthRejected`, `auth_test.go:39-41`) | ✅ |
| B-076 | Password compare is constant time. | `server/server.go:207` | n/a (not observable) | n/a |
| B-077 | Per-remote ACL at config time: for each remote the user's list must match its `UserAddr` (`host:port`, `R:<lhost>:<lport>` for reverse, `socks` for socks) else reply `access to '<addr>' denied`. | `server/server_handler.go:125-134`, `share/settings/remote.go:243-251` | `TestSocksRemoteConfigACL` (socks), `TestACLConfigDeniedMessages` (host:port, `R:`, socks text), `TestACLConfigOneDeniedRemoteRejectsAll`, `TestACLClientReportsDenial`; channel-time: `TestACLChannelDenied`/`Allowed`, `TestACLNoAuthAllowsAnyChannel`, `TestACLSocksChannelDeniedReason` | ✅ per expectations |
| B-078 | The same ACL is re-checked on every new channel (not only at config), against the live user index. | `server/server_handler.go:166-175` | `TestSocksChannelDenied`, `TestSocksChannelAllowed`, `TestACLChannelAllowed` | ✅ per expectations |
| B-079 | `socks` access requires an authfile entry matching `socks` (when an authfile exists). | `main.go:277-283` | `TestSocksEndToEnd`, `TestSocksChannelAllowed`, `TestSocksChannelDenied`, `TestSocksRemoteConfigACL` | ✅ |
| B-183 | The server's only SSH auth method is password: after a failed attempt it advertises `password` alone, so a client that could also use publickey or keyboard-interactive never tries them. Seen only by a raw SSH peer (Go's client always sends a password). | `server/server.go:118` (only a `PasswordCallback`) | `TestServerOffersOnlyPasswordAuth` | ✅ `server/src/session.rs` `ssh_config` (`methods` = password; was russh's default set, crs-lzf) |

## 6. TLS

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-080 | Server TLS on when both `--tls-key` and `--tls-cert` are set; logs `Listening on https://<host>:<port>`, else `http://`. Missing/invalid cert fails startup. | `server/server_listen.go:26,38-44,50-56` | `TestTLS`, `TestTLSServerLogsHTTPS`, `TestTLSServerMissingCertFileIsFatal` | ✅ per expectations |
| B-081 | Only one of `--tls-key`/`--tls-cert` set: TLS is silently **not** enabled (plain HTTP). | `server/server_listen.go:26` | `TestServerHalfTLSConfigurationStaysPlainHTTP` | ✅ (`server/src/lib.rs:89`) |
| B-082 | `--tls-domain` (repeatable): LetsEncrypt via autocert, logs `Accepting LetsEncrypt TOS and fetching certificate...`, `LetsEncrypt cache directory <dir>`, and a port-443 warning `(WARNING: LetsEncrypt will attempt to connect to your domain on port 443)` on the Listening line. Using it with key+cert: `cannot use key/cert and domains`. Cache `$CHISEL_LE_CACHE` (default `$HOME/.cache/chisel`, `-` disables), email `$CHISEL_LE_EMAIL`. | `server/server_listen.go:25-37,60-87` | `TestTLSDomainWithKeyCertIsFatal` (conflict check); Rust-only Pebble integration test (`crates/cli/tests/letsencrypt.rs`; Go has no directory override) | ✅ lazy tls-alpn-01 via `instant-acme`; renewal happens on the next handshake within 30 days of expiry, not on a timer (bead crs-ka4.4 follow-up). Test-only `$CHISEL_LE_DIRECTORY`/`$CHISEL_LE_DIRECTORY_CA` |
| B-083 | `--tls-ca` on the server (file or directory of PEM bundles) enables **mutual TLS** (`RequireAndVerifyClientCert`); logs `Loaded CA path: <p>`. Missing path or non-PEM content fails startup. | `server/server_listen.go:89-148` | `TestMTLS`, `TestMTLSCADirectory`, `TestTLSMissingClientCert`, `TestTLSMissingClientCA`, `TestMTLSWithSkipVerify`, `TestTLSServerMissingCAIsFatal`, `TestMTLSServerLogsLoadedCAPath`, `TestMTLSUntrustedClientCertRejected`, `TestMTLSCADirectoryMissingClientCertRejected`, `TestMTLSCADirectoryUntrustedClientCertRejected`, `TestMTLSCADirectoryMultipleFiles`, `TestTLSServerWithoutCAIgnoresClientCert` | ✅ per expectations; ✅ log line (`server/src/lib.rs:94-96`) |
| B-084 | Client `--tls-ca` (wss only): replaces system roots; logs `client: TLS verification using CA <p>`. Missing file: `Failed to load file: <p>`; no PEM: `Failed to decode PEM: <p>`. Server cert signed by a CA validates (incl. host name). | `client/client.go:129-139` | `TestTLS`, `TestTLSCASignedServerCert`, `TestTLSSelfSignedRejectedWithoutCA`, `TestTLSWrongCARejected`, `TestTLSClientMissingCAFileIsFatal`, `TestTLSClientInvalidCAPEMIsFatal`, `TestTLSClientCALogLine`, `TestTLSCARejectsCertNotCoveringDialledHost`, `TestTLSClientCAReplacesSystemRoots` (SSL_CERT_FILE), `TestTLSClientTrustsSystemRootsViaSSLCertFile`, `TestTLSClientRejectsUntrustedSystemRoots` (no `--tls-ca`: system roots, `client/client.go:125-139`) | ✅ per expectations |
| B-085 | Client `--tls-skip-verify` logs `client: TLS verification disabled` and accepts any certificate. | `client/client.go:126-128` | `TestTLSSkipVerify`, `TestTLSSkipVerifyLogsWarning` | ✅ |
| B-086 | Client mTLS needs both `--tls-cert` and `--tls-key`, else `Please specify client BOTH cert and key`; a bad pair: `Error loading client cert and key pair: …`. These flags only take effect for `https`/`wss` servers. | `client/client.go:140-149` | `TestMTLS`, `TestMTLSCADirectory`, `TestTLSClientCertWithoutKeyIsFatal` | ✅ |
| B-087 | A TLS failure on the client surfaces as `client: Connection error: …` and never `Connected`. | `client/client_connect.go:103-106`, `client/client_connect.go:20-56` | `TestTLSSelfSignedRejectedWithoutCA`, `TestTLSWrongCARejected` (`assertTLSRejected`, `tls_test.go:48`) | ✅ |
| B-088 | TLS version/cipher policy is whatever Go's `crypto/tls` defaults are for the build (no explicit `MinVersion`/`CipherSuites`). | `server/server_listen.go:95-97`, `client/client.go:121` | n/a (a TLS-policy comparison is not black-box observable: Go's defaults move with the Go release the binary is built with, and rustls' defaults are a different set by design. Recorded in [decisions/0003](decisions/0003-tls-policy-and-wire-form-not-observable.md)) | ⚠️ rustls defaults, not compared |

## 7. Remote syntax (`<remote>` strings)

All rows are decoded by `settings.DecodeRemote` (`share/settings/remote.go:46-151`). Go unit tests
and `fixtures/remotes` cover the parser exhaustively; the **conformance** column lists only e2e
coverage through the real binaries.

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-090 | Forms: `port`, `host:port`, `lport:host:rport`, `lhost:lport:rhost:rport`; 0 or ≥5 colon parts: `Invalid remote`. Defaults: local host `0.0.0.0`, local port = remote port, remote host `127.0.0.1`, proto `tcp`. | `share/settings/remote.go:52-54,111-134` | `TestBase`, `TestMultipleRemotes`, `TestConcurrentConnectionsOneRemote`, `TestRemoteFormsDecodeToServerAddress`, `TestRemoteInvalidFormsAreRejected`, `TestRemoteInvalidFormReasons`, `TestRemoteLocalHostDefaultsToAllInterfaces` | ✅ `core/src/remote.rs` (fixture-driven) |
| B-091 | `/udp` or `/tcp` suffix (case-insensitive), lowercased; local and remote protos must match (`cross-protocol remotes are not supported yet`). | `share/settings/remote.go:73-80,129-140,172-183` | `TestRemoteFormsDecodeToServerAddress` (`/TCP`), `TestRemoteProtocolSuffixIsCaseInsensitive`, `TestRemoteCrossProtocolIsRejected`. UDP forwarding: `TestUDPForward`, `TestUDPReverse` (conformance/udp_test.go) | ✅ parse; ✅ UDP forwarding (`tunnel/src/udp.rs`) |
| B-092 | IPv6 hosts in brackets `[::1]:3000:…`. | `share/settings/remote.go:52` | `TestRemoteFormsDecodeToServerAddress` (bracketed hosts, decode only: no IPv6 data path, the sandbox may lack ::1) | ✅ parse (fixtures) |
| B-093 | Port must be 1–65535 (`Missing ports` / `Invalid host` otherwise). | `share/settings/remote.go:99-104,153-162` | `TestRemoteInvalidFormsAreRejected`, `TestRemoteInvalidFormReasons` | ✅ parse |
| B-094 | `R:` prefix marks a reverse remote. | `share/settings/remote.go:44,47-51` | `TestReverse`, `TestMultipleRemotesMixedDirections`, `TestReverseListenerReleasedOnDisconnect` | ✅ |
| B-095 | `socks` remote: local host defaults `127.0.0.1`, local port `1080`; TCP only (`SOCKS remotes require TCP; use udpsocks…`). | `share/settings/remote.go:62-67,112-119,141-143` | `TestSocksEndToEnd`, `TestSocksForwardNoAuth`, `TestSocksReverse` | ✅ |
| B-096 | `udpsocks` remote: one shared TCP+UDP port; errors `udpsocks accepts one shared TCP and UDP port`, `udpsocks port must be between 1 and 65535`, `udpsocks accepts one local interface`, `udpsocks requires a TCP and UDP listener; stdio is unsupported`. | `share/settings/remote.go:63-65,82-97,144-146` | `TestSocksUDP` | ✅ |
| B-097 | `stdio:host:port` forwards the process's stdin/stdout; cannot be reversed (`stdio cannot be reversed`); at most one per client. Each pass is one connection of the `tun: proxy#stdio=>…` proxy, numbered and logged as a TCP listener's: `conn#N: Open` and `Close (sent X received Y)` at debug, `conn#N: Stream error: …` at info. | `share/settings/remote.go:68-72,147-149`, `client/client.go:164-169`, `share/tunnel/tunnel_in_proxy.go:113-123,158-183` | `TestStdioRemote`, `TestStdioReopensChannelAfterTargetCloses`, `TestStdioClientLogsConnOpenAndClose`, `TestStdioClientLogsStreamErrorPerPass` | ✅ per expectations |
| B-098 | Wire form of a remote (`Encode`) and its server-side `UserAddr`. | `share/settings/remote.go:200-251` | n/a (wire form is checked by `fixtures/` and the Go unit tests; its only black-box effect, the `UserAddr` text in ACL denials, is `TestACLConfigDeniedMessages`. See [decisions/0003](decisions/0003-tls-policy-and-wire-form-not-observable.md)) | ✅ |

## 8. Tunnelling behaviour

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-100 | Forward TCP: client listens on the local address, server dials the remote. | `share/tunnel/tunnel_in_proxy.go`, `share/tunnel/tunnel_out_ssh.go` | `TestSmokeLocalTCPForward`, `TestBase`, `TestMultipleRemotes`, `TestConcurrentConnectionsOneRemote`, `TestHalfCloseThroughTunnel`, `TestLargeTransfersKeepAlive`, `TestDialFailureClosesLocalConn`, `TestDialFailureRejectsChannel` | ✅ |
| B-101 | Reverse TCP: server listens (needs `--reverse`), client dials. | `server/server_handler.go:184-191` | `TestReverse`, `TestMultipleRemotesMixedDirections`, `TestReverseMultipleRemotes`, `TestReverseLocalHostOverride`, `TestReverseClientDialFailureLogged`, `TestHalfCloseThroughReverseTunnel` | ✅ |
| B-102 | Reverse listeners are released when the owning client disconnects, so a reconnecting client can rebind. | `server/server_handler.go:178-192` | `TestReverseListenerReleasedOnDisconnect` | ✅ |
| B-103 | Server cannot bind a reverse remote: reply `Server cannot listen on <remote>`; the session is rejected (one bad remote rejects all). | `server/server_handler.go:141-145` | `TestReverseBindFailureRejectsSession`, `TestReverseBindFailureLeavesServerUsable`, `TestReverseBindFailureOneOfManyRejectsAll` | ✅ (passes rust-go, go-rust, rust-rust) |
| B-104 | SOCKS5 CONNECT through a `socks` remote; refused destinations are reported as a SOCKS failure reply. | `share/tunnel/socks_proxy.go`, `share/tunnel/tunnel_out_ssh.go` | `TestSocksEndToEnd`, `TestSocksConnectRefusedReportsFailure`, `TestHalfCloseThroughSocks` | ✅ |
| B-105 | `R:socks`: client hosts the SOCKS5 exit; server listens on 1080 by default. | `main.go:289-291` | `TestSocksReverse` | ✅ |
| B-106 | SOCKS5 UDP ASSOCIATE through `udpsocks` (extension; relay on the same TCP+UDP port; `SOCKS UDP unavailable…` fallbacks). | `share/tunnel/socks_proxy.go:45-67,249-286`, `share/tunnel/socks_udp.go` | `TestSocksUDP`, `TestSocksUDPAssociations`, `TestSocksUDPRejectsUnassociatedAndMalformedPackets`, `TestSocksUDPBindFailureKeepsTCP`, `TestSocksUDPDisconnectClosesControl`, `TestSocksUDPTransferPort`, `TestSocksUDPSourcePortSurvivesIdle`, `TestSocksUDPOverload`, `TestSocksUDPChannelUnavailableLogsReason`, `TestSocksTCPChannelUnavailableLogsReason`, `TestSocksUDPLogsListening` | ✅ (`tunnel/src/socks_relay.rs`, `socks_udp.rs`) |
| B-107 | UDP remotes (`/udp`): gob-framed datagrams, peer limit `$CHISEL_UDP_MAX_CONNS`, deadline `$CHISEL_UDP_DEADLINE`, max `$CHISEL_UDP_MAX_SIZE`. | `share/tunnel/tunnel_in_proxy_udp.go:47-54`, `share/tunnel/udp.go` | `TestUDPForward`, `TestUDPReverse`, `TestUDPConnCapRecovery`, `TestSocksUDPAssociationLimit`, `TestSocksUDPDestinationLimit`, `TestSocksUDPPacketSizeLimit` | ✅ per expectations (`tunnel/src/udp.rs`) |
| B-108 | HTTP CONNECT and SOCKS5 outbound proxy support. | `client/client.go:280-310` | `TestViaHTTPConnectProxy`, `TestViaSocks5Proxy` | ✅ per expectations (see B-047) |
| B-109 | Config verification timeout: if no `config` request arrives within `$CHISEL_CONFIG_TIMEOUT` (10 s) the server closes the connection (debug `Timeout waiting for configuration`). A connection closed before config does not crash the server. | `server/server_handler.go:86-100` | `TestConnCloseBeforeConfig` (no panic), `TestConfigTimeoutClosesConnectionWithoutConfig` (timeout), `TestSlowConfigTimeoutDefaultIs10s` (slow lane: default 10 s) | ✅ `TestConnCloseBeforeConfig` |
| B-110 | Server logs when client and server versions differ (`Client version (x) differs from server version (y)`), skipping `0.0.0*`/empty dev versions. | `server/server_handler.go:114-123` | `TestDevClientVersionNotLogged`, `TestDevServerNeverLogsVersionMismatch`, `TestEqualVersionNotLogged` (raw SSH peer sets the config `Version`), `TestVersionMismatchIsLogged` (exact text; dev-built servers never log, so it falls back to a Go build stamped via `-X share.BuildVersion`: pins Go only, a stamped Rust server needs `CHISEL_BUILD_VERSION` at build time) | ✅ (`server/src/handshake.rs`, `session.rs`) |
| B-111 | A listener on the default wildcard host (`0.0.0.0`) is dual-stack: Go's `net.Listen("tcp", "0.0.0.0:p")` opens an `AF_INET6` socket with `IPV6_V6ONLY=0`, so an IPv6 client (`::1`) reaches a forward remote's local listener, a reverse remote's listener and the server's own listener. UDP remotes likewise (`net.ListenUDP`), each client answered in its own family. | `share/tunnel/tunnel_in_proxy.go` (`net.Listen`), `share/tunnel/tunnel_in_proxy_udp.go:39` (`net.ListenUDP`), `server/server.go` (`listener`); Go `net/ipsock_posix.go` `favoriteAddrFamily` | `TestWildcardListenersAcceptIPv6Clients`, `TestWildcardUDPListenersAcceptIPv6Clients` | ✅ per expectations |

## 9. HTTP surface of the server

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-120 | WebSocket upgrade with `Sec-WebSocket-Protocol: chisel-v3` is handled as a chisel client. | `server/server_handler.go:21-27` | all client tests | ✅ |
| B-121 | WebSocket upgrade with another subprotocol logs `server: ignored client connection using protocol '<p>', expected 'chisel-v3'` and falls through to the HTTP routes below. | `server/server_handler.go:28-31` | `TestOtherSubprotocolFallsThroughToRoutes`, `TestOtherSubprotocolIsLogged` | ✅ per expectations |
| B-122 | With `--backend`, every non-chisel request is reverse-proxied. | `server/server_handler.go:33-36` | `TestBackendProxiesPlainHTTP`, `TestBackendShadowsHealthAndVersion` | ✅ per expectations |
| B-123 | Otherwise `GET /health` → `200 OK\n`. | `server/server_handler.go:38-41` | `TestHealthEndpoint` | ✅ per expectations |
| B-124 | `GET /version` → `200` with the bare build version, no newline. | `server/server_handler.go:42-44` | `TestVersionEndpointMatchesCLIVersion` | ✅ per expectations |
| B-125 | Everything else → `404` body `Not found`. | `server/server_handler.go:47-48` | `TestUnknownPathIsNotFound` | ✅ per expectations |
| B-126 | WebSocket origin is not checked. | `server/server.go:49-52` | `TestWebSocketOriginIsNotChecked` | ✅ |
| B-127 | With `--backend`, a backend that cannot be reached is answered `502 Bad Gateway` with `Content-Length: 0` and an empty body, and logged as `http: proxy error: <dial error>` (standard logger, no `server:` prefix), e.g. `dial tcp 127.0.0.1:1: connect: connection refused`. | `server/server.go:132-136` (`httputil.NewSingleHostReverseProxy`); Go `net/http/httputil` `defaultErrorHandler` | `TestBackendUnreachableIsBadGatewayAndLogged` | ✅ per expectations |

## 10. Process lifecycle, signals, retries

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-130 | Server `SIGTERM`/`SIGINT`: graceful shutdown, exit 0. A second signal logs `second interrupt signal, forcing exit` and exits 1. | `share/cos/signal.go:18-33`, `main.go:218` | `TestServerSIGTERMExitsZero`, `TestServerSIGINTExitsZero`; `TestServerSecondSignalForcesExit` | ✅ |
| B-131 | Client `SIGTERM`/`SIGINT`: logs `client: Cancelled`, exits 0. | `client/client_connect.go:30-33,70-72` | `TestClientSIGTERMExitsZero`, `TestClientSIGINTExitsZero` | ✅ |
| B-132 | Server shutdown closes connected clients' tunnels (the client sees `Disconnected`). Grace for in-flight HTTP is `$CHISEL_SHUTDOWN_GRACE` (5 s). | `share/cnet/http_server.go:57-72` | `TestServerSIGTERMClosesClientTunnels`, `TestShutdownGraceBoundsInFlightRequests` (grace) | ✅ |
| B-133 | `SIGUSR2` logs `received SIGUSR2, go-routines: N, go-memory-usage: X` (posix). Go hard-codes signal 0x1f (SIGUSR2 on darwin/bsd but SIGSYS on linux), so the conformance tests send 0x1f; a real SIGUSR2 kills the Go process on linux. | `share/cos/signal.go:16-31` | [decisions/0002](decisions/0002-stats-signal-number.md); `TestServerStatsSignalLogsStats`, `TestClientStatsSignalLogsStats`; `signals.rs` (`*_sigusr2_logs_stats_*`, Rust process tests) | ✅ Rust equivalent: go-routines = live tokio tasks, go-memory-usage = RSS (`VmRSS`), formatted like `sizestr`; wording is Go's |
| B-134 | `SIGHUP` on the client cuts the reconnect backoff short. | `share/cos/signal.go:34-47`, `client/client_connect.go:68` | `TestClientSIGHUPCutsBackoffShort`; `signals.rs` `client_sighup_cuts_the_retry_wait_short` | ✅ (handler stays installed after the wait, so a stray SIGHUP is ignored rather than fatal as in Go) |
| B-135 | Reconnect loop with exponential backoff (`Min`, `Max` from B-046); backoff resets after a connection that lasted >5 s. Logs `Connection error: <e> (Attempt: n/max|unlimited)`, `Retrying in <d>...`, `Disconnected`, `Give up`. | `client/client_connect.go:20-75,141-143` | `TestClientReconnectsAfterServerRestart` (`Retrying in`, second `Connected`), `TestClientGivesUpAfterMaxRetryCount` (`Give up`), `TestClientExitsWhenServerDropsAndRetriesExhausted` (`Disconnected`). `Retrying in` is asserted to appear exactly `--max-retry-count` times. `TestClientBackoffGrowsAndIsCapped` (delays double up to max), `TestClientBackoffResetsAfterStableSession` (reset after >5 s), `TestClientBackoffKeepsGrowingAfterShortSession` (no reset for a session <5 s), `TestClientRetryCountResetsAfterStableSession` (the `--max-retry-count` budget also resets), `TestClientLogsAttemptCounts` (`(Attempt: n/max)`), `TestClientLogsConnectionErrorOnReset` (a reset session logs `Connection error: … connection reset by peer`; a clean close logs none) | ✅ per expectations; counts unverified |
| B-136 | Client logs `Connected (Latency <d>)` after the server accepts the config. A config rejection returns the server's message as the connection error. | `client/client_connect.go:126-138` | `TestSmokeLocalTCPForward`, `TestAuth` (`Connected`) | ✅ |
| B-137 | Client `Ready`/connection wait: tunnel waits `$CHISEL_SSH_WAIT` (35 s) for an SSH connection before failing a local connection. | `share/tunnel/tunnel.go:121-130` | `TestSSHWaitDropsLocalConnectionWhenNotConnected`, `TestSlowSSHWaitDefaultIs35s` (slow lane: default 35 s) | ✅ per expectations |
| B-138 | Pings every `--keepalive`, timeout `$CHISEL_PING_TIMEOUT` (default = keepalive); `ping timeout` closes the connection. | `share/tunnel/tunnel.go:187-234` | `TestServerClosesSessionOnPingTimeout` (server side, `CHISEL_PING_TIMEOUT`); `TestKeepAliveReconnectsAfterDeadLink` (client side), `TestClientPingTimeoutDetectsDeadLinkSooner` (client `CHISEL_PING_TIMEOUT`) | ✅ `core::keepalive::run` shared by client and server; `CHISEL_PING_TIMEOUT` honoured on both (russh patch 8 gives the server a named global request) |

## 11. Logging

Log output goes to **stderr** with Go's `log.Ldate|log.Ltime` stamp (`2026/11/24 04:21:16 `) and a
component prefix (`share/cio/logger.go:90-118`). Info is on by default for both commands
(`server/server.go:62`, `client/client.go:106`); `--verbose` adds debug.

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-140 | Format `YYYY/MM/DD HH:MM:SS <prefix>: <msg>`. | `share/cio/logger.go:90-112` | `TestLogLinesCarryGoTimestamp` | ✅ |
| B-141 | Prefixes: `server: `, `client: `, session forks `server: session#N: `, users `server: users: `, tunnel `client: tun: `, per-proxy `client: tun: proxy#<local>=><remote>: `, per-connection `…: conn#N: ` (`share/tunnel/tunnel.go:55`, `share/tunnel/tunnel_in_proxy.go:38,166`, `share/tunnel/tunnel_out_ssh.go:90`). | `share/cio/logger.go:125-143`, `server/server_handler.go:54` | `TestServerVerboseLogsDebugLines` (`session#1: Open`) | ✅ partly (`session#N`); others unverified |
| B-142 | Server startup lines: `Fingerprint …`, `User authentication enabled` (when any user), `Reverse proxy enabled`, `Listening on http(s)://host:port`. | `server/server.go:163-169`, `server/server_listen.go:56` | `TestSmokeLocalTCPForward` (`Listening`); fingerprint helper; `TestServerLogsUserAuthenticationEnabled`, `TestBackendLogsReverseProxyEnabled` | ✅ per expectations (`server/src/lib.rs:194`) |
| B-143 | Session lines (info): `session#N: Open (user=<name|-> addr=<ip:port> remotes=<enc,…>)` and `Close (user=… addr=… duration=<d>)[ (error <e>)]`. | `server/server_handler.go:149-198` | `TestServerVerboseLogsDebugLines`, `TestServerQuietOmitsDebugLines`, `TestLogLinesCarryGoTimestamp` (`session#1: Open`), `TestServerLogsSessionClose` (`Close` line) | ✅ (`server/src/session.rs`) |
| B-144 | Debug-only lines: server `Handshaking with <addr>...`, `Verifying configuration`; client `Handshaking...`, `Sending config`; tunnel `Created…`, `SSH connected/disconnected`, `Bound proxies`/`Unbound proxies`, `conn#N: Open [a/b]` / `sent X received Y` / `Close [a/b]` (server `session#N: tun: …`, client `tun: …`), proxy `conn#N: Open` / `Close (sent X received Y)`. Absent without `--verbose`. | `server/server_handler.go:62,84`, `client/client_connect.go:109,124`, `share/tunnel/tunnel.go:70-101,183-185` | `TestServerVerboseLogsDebugLines`, `TestClientVerboseLogsDebugLines`, `TestServerQuietOmitsDebugLines`, `TestClientQuietOmitsDebugLines` (the first four strings), `TestServerVerboseLogsTunnelLines`, `TestClientVerboseLogsTunnelLines`, `TestVerboseLogsReverseTunnelLines`, `TestQuietOmitsTunnelDebugLines` | ✅ (`chisel_tunnel::stats`); not ported: `SSH cancelled`, `Unknown request`, `No remote connection` on stdio/udp paths, UDP `acquired channel`/`lost channel`, SOCKS debug lines |
| B-145 | Tunnel lines (info): `tun: proxy#…: Listening`, `Closed`, `Accept error: …`, `Stream error: …`. | `share/tunnel/tunnel_in_proxy.go:61,71,114,144,176` | `TestClientLogsProxyListening`, `TestServerLogsReverseProxyListening`, `TestClientBindFailureNamesTheProxy` (bind failure: `tun: proxy#…: tcp: listen tcp …`, exit 1), `TestClientLogsStreamErrorWhenTheTargetRefuses`, `TestServerLogsStreamErrorWhenTheReverseTargetRefuses` (`…: conn#N: Stream error: ssh: rejected: connect failed ("dial tcp …")`, the exit side's dial error). `Closed` (stdio proxy context end) and `Accept error` (needs EMFILE) are not reachable from a black box | ✅ `Listening`, bind failure, `Stream error` and `Accept error` (unit-tested: the proxy stops, as Go's); `Closed` unverified |
| B-146 | Auth-failure lines: B-075. TLS lines: B-080, B-083–B-085. | see those rows | see those rows | see those rows |

## 12. Environment variables (complete list)

| ID | Variable | Read by | Default | Go source | Conformance | Rust today |
|---|---|---|---|---|---|---|
| B-150 | `AUTH` | server, client | none | `main.go:204-206,337-339` | `TestAuthFromEnvironment` | ✅ |
| B-151 | `HOST` | server | `0.0.0.0` | `main.go:186-191` | `TestServerHostFromEnvironment` | ✅ |
| B-152 | `PORT` | server | `8080` | `main.go:192-197` | `TestServerPortFromEnvironment` | ✅ |
| B-153 | `CHISEL_KEY` | server (deprecated) | none | `main.go:201-203` | `TestChiselKeyEnvironmentVariable`, `…Consistency`, `…FlagOverridesEnvironment` | ✅ |
| B-154 | `CHISEL_KEY_FILE` | server | none | `main.go:198-200` | `TestServerKeyFileFromEnvironment` | ✅ |
| B-155 | `CHISEL_LE_EMAIL`, `CHISEL_LE_CACHE` | server `--tls-domain` | `$HOME/.cache/chisel` | `server/server_listen.go:67-79` | Pebble integration test (see B-082) | ✅ |
| B-156 | `CHISEL_WS_BUFF_SIZE` | both (WebSocket buffers) | 0 | `server/server.go:51-52`, `client/client_connect.go:93-94` | `TestWSBufferSizeEnvironmentKeepsTunnelsWorking` (accepted, tunnels work; buffer effect not observable) | ✅ per expectations |
| B-157 | `CHISEL_WS_TIMEOUT` | client WebSocket handshake | 45 s | `client/client_connect.go:90` | `TestWSTimeoutAbortsStalledHandshake` | ✅ per expectations |
| B-158 | `CHISEL_SSH_TIMEOUT` | client SSH handshake (in name only) | 30 s, never applied | `client/client.go:193`, `client/client_connect.go:110` | `TestSSHTimeoutDoesNotAbortStalledSSHHandshake` (a server that upgrades the WebSocket then stalls keeps the client waiting despite `CHISEL_SSH_TIMEOUT=1s`). Go sets `ssh.ClientConfig.Timeout` but connects with `ssh.NewClientConn`, which ignores it (x/crypto only uses it for `ssh.Dial`'s TCP connect). An upstream bug: [upstream-notes.md](upstream-notes.md#chisel_ssh_timeout-is-never-applied) | ✅ not read, matching Go |
| B-159 | `CHISEL_CONFIG_TIMEOUT` | server waits for `config` | 10 s | `server/server_handler.go:89` | `TestConfigTimeoutClosesConnectionWithoutConfig` | ✅ per expectations |
| B-160 | `CHISEL_SSH_WAIT` | tunnel waits for SSH | 35 s | `share/tunnel/tunnel.go:127` | `TestSSHWaitDropsLocalConnectionWhenNotConnected`, `TestSlowSSHWaitDefaultIs35s` (slow lane: default) | ✅ per expectations |
| B-161 | `CHISEL_PING_TIMEOUT` | keepalive ping | = `--keepalive` | `share/tunnel/tunnel.go:191` | `TestServerClosesSessionOnPingTimeout`, `TestClientPingTimeoutDetectsDeadLinkSooner` | ✅ per expectations |
| B-162 | `CHISEL_DIAL_TIMEOUT` | SOCKS dial / UDP resolve | 30 s | `share/tunnel/socks_proxy.go:179,281`, `share/tunnel/socks_udp.go:79` | `TestDialTimeoutCutsOffStalledSocksHandshake`, `TestDialTimeoutRejectsUnreachableTarget`, `TestDialTimeoutRejectsUnreachableReverseTarget` (the client as the exit side), `TestSlowDialTimeoutDefaultIs30s` (slow lane: default) (the `socks_udp.go:79` UDP-resolve site is not covered) | ✅ per expectations |
| B-163 | `CHISEL_UDP_MAX_SIZE`, `CHISEL_UDP_MAX_CONNS`, `CHISEL_UDP_DEADLINE` | UDP forwarding and `udpsocks` | 9012 / 100 / 15 s | `share/tunnel/socks.go:173-184`, `share/tunnel/tunnel_in_proxy_udp.go:49-52` | `TestUDPConnCapRecovery`, `TestSocksUDPAssociationLimit`, `TestSocksUDPDestinationLimit`, `TestSocksUDPPacketSizeLimit`, `TestSocksUDPSourcePortSurvivesIdle` | ✅ per expectations (`tunnel/src/udp.rs` `Limits`, `udpsocks` in `server/src/reverse.rs`) |
| B-164 | `CHISEL_SHUTDOWN_GRACE` | server drain | 5 s | `share/cnet/http_server.go:66` | `TestShutdownGraceBoundsInFlightRequests` | ✅ |
| B-165 | `EnvBool` helper (`1`/`true`) exists but nothing in the tree calls it. | `share/settings/env.go:32-35` | n/a | n/a |
| B-166 | Build tag `pprof` starts an HTTP profiler on `localhost:6060` and logs `[pprof] listening on 6060` (not in release builds). | `share/cos/pprof.go` | n/a (build tag `pprof`; not in the normal binary) | n/a |
| B-167 | `CHISEL_WS_READ_LIMIT` | both (WebSocket read limit, bytes) | 512 KiB | `share/cnet/conn_ws.go:28,38` | `TestWSDefaultReadLimitDropsOversizedPreAuthMessage`, `TestWSLargeConfigMessageAccepted`, `TestWSReadLimitEnvLowersLimit` | ✅ per expectations |

## 13. Embedding API (Go's library packages)

Go's `server` and `client` packages are a library API as well as the binary's internals. None of it is observable through the binary, so the conformance column is n/a; the Rust column names the `chisel_rs` method that stands for each Go one and the Rust tests that cover it ([decision 0004](decisions/0004-embedding-api.md)). Server tests are in `crates/server/tests/handle.rs`, client tests in `crates/client/tests/handle.rs`, and an end-to-end embed in `crates/cli/tests/facade.rs` and `crates/cli/examples/embed.rs` (CI runs it).

| ID | Behaviour | Go source | Conformance | Rust today |
|---|---|---|---|---|
| B-168 | `server.NewServer(*Config)` loads the users (the `--auth` user pinned), the host key, the backend URL and the TLS files; no network I/O. | `server/server.go:56-144` | n/a (library API) | ✅ `chisel_rs::server::Server::new`, typed `Error` per cause (`an_invalid_auth_string_is_an_auth_error_with_gos_text` and siblings) |
| B-169 | `Server.Run(host, port)` is `Start` then `Wait`. | `server/server.go:148-153` | n/a (library API) | ✅ `chisel_rs::server::Server::run` |
| B-170 | `Server.Start` / `Server.StartContext(ctx, host, port)` log the fingerprint, bind and serve in the background; cancelling `ctx` stops accepting, drains for `SHUTDOWN_GRACE`, then closes. | `server/server.go:156-181`, `share/cnet/http_server.go:46-74` | n/a (library API) | ✅ `chisel_rs::server::Server::start` (port `0` and `local_addr` are Rust additions); the cancelled context is `chisel_rs::server::Server::shutdown` (`start_listens_and_shutdown_ends_wait`) |
| B-171 | `Server.Wait` blocks until the server stops; a normal close is `nil`; before `Start` it is `not started yet`. | `server/server.go:184-186`, `share/cnet/http_server.go:85-100` | n/a (library API) | ✅ `chisel_rs::server::Server::wait`, from several tasks at once (`several_tasks_can_wait`, `wait_before_start_is_not_started`) |
| B-172 | `Server.Close` closes at once, with no grace period. | `server/server.go:189-191`, `share/cnet/http_server.go:76-83` | n/a (library API) | ✅ `chisel_rs::server::Server::close`; nothing listens once `wait` returns (`close_ends_wait_at_once`). Dropping a `Server` closes it too (Go leaks it). |
| B-173 | `Server.GetFingerprint` returns the host key's SHA256 fingerprint. | `server/server.go:194-196` | n/a (library API) | ✅ `chisel_rs::server::Server::fingerprint` (`the_fingerprint_is_fixed_by_the_seed`) |
| B-174 | `Server.AddUser(user, pass, addrs...)` compiles each address regex, fails on the first bad one, and adds or replaces the user. | `server/server.go:220-235`, `share/settings/users.go:59-61` | n/a (library API) | ✅ `chisel_rs::server::Server::add_user` (`runtime_user_management_reaches_the_live_index`, `add_user_rejects_a_bad_pattern_and_reset_users_too`) |
| B-175 | `Server.DeleteUser` (`Users.Del`) removes a user, the pinned `--auth` user included. | `server/server.go:238-240`, `share/settings/users.go:52-56` | n/a (library API) | ✅ `chisel_rs::server::Server::delete_user` (`remove_deletes_any_user_including_the_pinned_one`) |
| B-176 | `Server.ResetUsers` replaces every user, the pinned one included; an authfile reload then restores the file's users plus the pinned ones, dropping run-time users. | `server/server.go:244-246`, `share/settings/users.go:65-73,239` | n/a (library API) | ✅ `chisel_rs::server::Server::reset_users` (`replace_swaps_every_user_and_the_last_of_a_name_wins`, `reload_drops_users_added_at_run_time_and_restores_the_pinned_one`) |
| B-177 | `client.NewClient(*Config)` validates remotes (free local ports included), the server URL, the proxy URL, auth and TLS files, in that order; no connection. | `client/client.go:74-205` | n/a (library API) | ✅ `chisel_rs::client::Client::new`, typed `Error` per cause (`a_bad_remote_is_a_remote_error_with_gos_text` and siblings) |
| B-178 | `Client.Run` is `Start` then `Wait`. | `client/client.go:207-214` | n/a (library API) | ✅ `chisel_rs::client::Client::run` |
| B-179 | `Client.Start(ctx)` binds the local listeners and runs the connection loop in the background; cancelling `ctx` stops it. | `client/client.go:255-278` | n/a (library API) | ✅ `chisel_rs::client::Client::start`; the cancelled context is `chisel_rs::client::Client::close` |
| B-180 | `Client.Ready(ctx)` blocks until an SSH connection is live, `false` if `ctx` ends first. | `client/client.go:315-317`, `share/tunnel/tunnel.go:140-142` | n/a (library API) | ✅ `chisel_rs::client::Client::ready`, `false` if the client stops first; a deadline is `tokio::time::timeout` (`ready_once_connected_and_close_ends_wait`) |
| B-181 | `Client.Wait` blocks while the client runs; running out of retries is an error. | `client/client.go:320-322`, `client/client_connect.go:20-75` | n/a (library API) | ✅ `chisel_rs::client::Client::wait`, `Error::Connection` when the retries run out (`a_wrong_fingerprint_gives_up_with_a_connection_error`); the listeners are released first (`giving_up_releases_the_local_listeners_before_wait_returns`) |
| B-182 | `Client.Close` stops the client. | `client/client.go:325-330` | n/a (library API) | ✅ `chisel_rs::client::Client::close`; dropping a `Client` stops it too (`dropping_a_running_client_closes_its_listeners`) |

## Notes for follow-ups

* Code-path gaps seen from the Go side (coverage of the suite against `go build -cover`), and the
  paths neither the suite nor this catalogue covers: [conformance/coverage/README.md](../conformance/coverage/README.md).

* Exit code for usage errors (B-007/B-008) and bare `chisel` (B-004): Go 1/0, Rust 2/2. Decide
  whether to match Go (clap's `error.exit()` can be replaced) or record a decision in
  `docs/decisions/`.
* `crates/cli/tests/cli.rs` asserts several behaviours (flag names, keygen, usage code 2)
  that no conformance test covers; they are Rust-only guards, not parity proof.
* Unit-tested in Go but not e2e: `share/settings` (remote parsing, users reload),
  `share/tunnel` (UDP, SOCKS, keepalive), `share/ccrypto` fixtures. They are reachable through
  `fixtures/` for the Rust side.

## Summary

<!-- SUMMARY:START -->
Counts exclude rows marked `n/a` (not observable). **Covered** means at least one conformance test exercises the item; rows marked *(partial)* below are covered in part, with the uncovered remainder named in the row. **Not in all four combos** counts covered rows with a test missing from at least one `conformance/expectations/<combo>.txt`.

Generated by `scripts/behaviour-check --write`; CI runs `--check`.

| Area | Covered | UNCOVERED | Not in all four combos | Total |
|---|---|---|---|---|
| Command line, help, version, exit codes | 12 | 0 | 0 | 12 |
| Server flags and environment | 12 | 0 | 0 | 12 |
| Client flags and environment | 12 | 0 | 0 | 12 |
| Keys and fingerprints | 7 | 0 | 0 | 7 |
| Authentication and authorisation | 10 | 0 | 0 | 10 |
| TLS | 8 | 0 | 0 | 8 |
| Remote syntax (`<remote>` strings) | 9 | 0 | 0 | 9 |
| Tunnelling behaviour | 12 | 0 | 0 | 12 |
| HTTP surface of the server | 7 | 0 | 0 | 7 |
| Process lifecycle, signals, retries | 9 | 0 | 0 | 9 |
| Logging | 6 | 0 | 0 | 6 |
| Environment variables (complete list) | 15 | 0 | 0 | 15 |
| **Total** | **119** | **0** | **0** | **119** |

### UNCOVERED, by area

(none)


### Covered but not in all four combos, by area

(none)
<!-- SUMMARY:END -->
