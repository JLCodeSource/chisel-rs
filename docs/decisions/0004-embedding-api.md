# 0004: A stable embedding API for v0.2

Status: accepted and implemented (bead crs-5pn: crs-lxw, crs-00s, crs-caq, crs-foa). crs-mkj's rows are B-168 to B-182 in [behaviour.md](../behaviour.md).

## Context

v0.1 publishes the library crates (`chisel-rs-core`, `-tunnel`, `-client`, `-server`) only so
that `cargo install chisel-rs` works. Their docs say "no stable API". The only entry points are
`chisel_server::run(ServerArgs)` and `chisel_client::run(ClientArgs)`. Each one builds its own
tokio runtime, installs the signal handlers, blocks until exit and returns a `String` error.
`ServerArgs` and `ClientArgs` are clap structs.

Go chisel can be embedded: its `server` and `client` packages are a library API, and `main.go`
is a thin layer over them.

- Server (`server/server.go`):
  - `NewServer(*Config) (*Server, error)` (`:56-144`): loads users, reads or derives the key,
    parses the backend URL. It does no I/O on the network.
  - `Run(host, port)` = `Start` + `Wait` (`:148-153`).
  - `Start` / `StartContext(ctx, host, port)` (`:156-181`): logs the fingerprint, binds, serves
    in the background. Cancelling `ctx` shuts down gracefully: `Shutdown` with a
    `SHUTDOWN_GRACE` deadline, then `Close` (`share/cnet/http_server.go:46-74`).
  - `Wait()` (`:184-186`): blocks until the server stops. A normal close is `nil`
    (`http_server.go:85-100`).
  - `Close()` (`:189-191`): forcible close, with no grace period (`http_server.go:76-83`).
  - `GetFingerprint()` (`:194-196`).
  - `AddUser(user, pass, addrs...) error` (`:220-235`): compiles each regex and fails on the
    first bad one. `DeleteUser(user)` (`:238-240`). `ResetUsers([]*User)` (`:244-246`)
    replaces the whole index, the pinned `--auth` user included
    (`share/settings/users.go:65-73`).
  - An authfile reload replaces the index with the file's users plus the pinned users
    (`users.go:202-240`). That drops users added through `AddUser`.
- Client (`client/client.go`):
  - `NewClient(*Config) (*Client, error)` (`:74-205`): validates the URL, TLS files, remotes
    (`CanListen` included), proxy URL and auth.
  - `Run()` = `Start` + `Wait` (`:207-214`).
  - `Start(ctx)` (`:255-278`): starts the connection loop and the local listeners in an
    errgroup. Cancelling `ctx` stops the client.
  - `Ready(ctx) bool` (`:315-317`): blocks until a live SSH connection exists, or `false` when
    `ctx` ends first.
  - `Wait()` (`:320-322`). `Close()` (`:325-330`) cancels the client.
- `main.go` stays outside the library: the `$HOST`, `$PORT`, `$AUTH`, `$CHISEL_KEY` and
  `$CHISEL_KEY_FILE` fallbacks (`main.go:187-205`, `:338`), `--hostname` / `--sni` mapped
  onto `Headers` and `TLS.ServerName` (`:341-347`), the verbose flag (`:211`, `:355`), the
  SIGUSR2 stats and the interrupt context (`:217-218`, `:361-362`), `--keygen` and `--pid`.
  Tuning variables read with `settings.Env*` (`CHISEL_WS_BUFF_SIZE`, `SHUTDOWN_GRACE`,
  `SSH_TIMEOUT`, …) are read by the library itself.

## Decision

### 1. One public crate: `chisel-rs`

The `chisel-rs` package becomes a library as well as the `chisel` binary. It is the only crate
with a stable API:

```text
chisel_rs::server::{Server, Config, TlsConfig, User, Error}
chisel_rs::client::{Client, Config, TlsConfig, Error}
chisel_rs::VERSION              // the build version string (`chisel --version`)
```

Cargo features: `server`, `client` and `cli`, all on by default. `cli` pulls in clap and is a
`required-features` of the `chisel` bin, so `cargo install chisel-rs` is unchanged. An embedder
writes `chisel-rs = { version = "0.2", default-features = false, features = ["client"] }` and
gets no clap and no server code.

The internal crates are **not** folded into one. Separate crates keep the build parallel and
keep incremental rebuilds small, and folding them is a large move that buys an embedder
nothing once a facade exists. They stay published (crates.io needs every dependency
published). Their docs keep saying "internal: use `chisel-rs`", and their items are
`#[doc(hidden)]` at the crate root. `chisel-rs` depends on them with exact pins
(`version = "=0.2.N"`), so a change in an internal crate can never break an embedder who stays
on one `chisel-rs` version. The whole workspace is released in lockstep, as it is today.

The API types are defined in the crate that implements them: `Server` in `chisel-rs-server`,
`Client` in `chisel-rs-client`. `chisel-rs` re-exports them. That keeps the handles next to the
code they drive, with no `pub` plumbing between crates just for the facade.

### 2. Configuration structs, no clap

The config structs are plain data. All fields are `pub`, the structs implement `Default`, and
they are `#[non_exhaustive]`. An embedder writes
`let mut c = Config::default(); c.reverse = true;`. Struct literals are not allowed, so fields
can be added in 0.2.x without a breaking change.

```rust
// chisel_rs::server
pub struct Config {
    pub key_seed: String,          // Go KeySeed (deprecated --key)
    pub key_file: String,          // path, or the inline "ck-" key
    pub auth_file: String,
    pub auth: String,              // "<user>:<pass>", pinned across reloads
    pub backend: String,           // Go Proxy (--backend / --proxy)
    pub socks5: bool,
    pub reverse: bool,
    pub keepalive: Duration,       // default 25s; ZERO disables
    pub tls: TlsConfig,            // key, cert, domains (ACME), ca
    pub verbose: bool,             // Go `s.Debug`
}

// chisel_rs::client
pub struct Config {
    pub server: String,
    pub remotes: Vec<String>,
    pub fingerprint: String,
    pub auth: String,
    pub keepalive: Duration,
    pub max_retry_count: Option<u32>,   // None = unlimited (Go -1)
    pub min_retry_interval: Duration,   // default 1s
    pub max_retry_interval: Duration,   // default 5m
    pub proxy: String,
    pub headers: Vec<(String, String)>, // Go http.Header; order kept
    pub tls: TlsConfig,                 // skip_verify, ca, cert, key, server_name
    pub verbose: bool,
}
```

Strings are `String` with `""` meaning unset, as in Go: an empty flag or env value already
means "unset" in the CLI (`non_empty` in both crates). That keeps the CLI mapping a plain copy
and matches Go's field-for-field. Durations are `std::time::Duration`. The CLI parses the Go
duration strings.

Like Go, the library does **not** read `$HOST`, `$PORT`, `$AUTH`, `$CHISEL_KEY` or
`$CHISEL_KEY_FILE`. Those fallbacks belong to the CLI. It **does** keep reading the
`CHISEL_*` tuning variables that Go's library reads itself (B-167 and friends), so an embedded
server behaves like an embedded Go server. Exposing them as config fields is a follow-on (crs-wfk), not a
0.2 promise.

Not mirrored in 0.2: Go's `client.Config.DialContext` (a custom dialer). That needs a public
stream trait; it is filed as a v0.3 extension.

### 3. Handles and async lifecycle

The handles need a tokio runtime. The library never builds one, and never installs signal
handlers or writes pid files. Those are the CLI's job, as in Go.

```rust
impl Server {
    pub fn new(config: Config) -> Result<Server, Error>;            // NewServer
    pub fn fingerprint(&self) -> &str;                              // GetFingerprint
    pub async fn start(&self, host: &str, port: &str) -> Result<(), Error>; // Start: binds, then serves on a spawned task
    pub fn local_addr(&self) -> Option<SocketAddr>;                 // Rust addition: the bound address (port "0")
    pub async fn wait(&self) -> Result<(), Error>;                  // Wait
    pub async fn run(&self, host: &str, port: &str) -> Result<(), Error>;   // Run
    pub fn shutdown(&self);   // StartContext's ctx cancel: stop accepting, grace, then close
    pub fn close(&self);      // Close: immediate
    pub fn add_user(&self, name: &str, pass: &str, addrs: &[&str]) -> Result<(), Error>;
    pub fn delete_user(&self, name: &str);
    pub fn reset_users(&self, users: Vec<User>) -> Result<(), Error>;
}

impl Client {
    pub fn new(config: Config) -> Result<Client, Error>;   // NewClient: all validation, no network
    pub async fn start(&self) -> Result<(), Error>;        // Start: connect loop + local listeners
    pub async fn ready(&self) -> bool;                     // Ready; wrap in tokio::time::timeout for a deadline
    pub async fn wait(&self) -> Result<(), Error>;         // Wait
    pub async fn run(&self) -> Result<(), Error>;          // Run
    pub fn close(&self);                                   // Close
}
```

- `new` is synchronous, like Go: reading the key file and the authfile and checking that the
  local ports are free are the only I/O it does.
- Go's `context.Context` becomes explicit methods. `StartContext(ctx)` is
  `start` + `shutdown()` when the embedder's own future resolves. `Ready(ctx)` is
  `tokio::time::timeout(d, client.ready())`. Rust has no ambient context, and taking a
  `CancellationToken` would add `tokio-util` to the public API for no gain.
- Methods take `&self`. `wait` can be awaited from several tasks at once (a `watch` channel
  inside). A handle is `Send + Sync`; an embedder who needs to share one wraps it in `Arc`.
- Dropping a handle calls `close()`, so a dropped server never leaks a listener. Go has no
  destructors and leaks it; that difference is deliberate and documented.
- Calling `start` twice returns `Error::AlreadyStarted`. `wait` before `start` returns
  `Error::NotStarted` (Go: `"not started yet"`, `http_server.go:89-93`).
- `User { name, pass, addrs: Vec<String> }` holds the regex *sources*. `add_user` and
  `reset_users` compile them and fail on the first bad pattern, as Go does
  (`server.go:220-235`). User management keeps Go's semantics exactly: `reset_users` also drops
  the pinned `auth` user, and an authfile reload drops users added at run time. Both
  surprises are documented on the methods.

### 4. Typed errors

`chisel_rs::server::Error` and `chisel_rs::client::Error` are `#[non_exhaustive]` enums that
implement `std::error::Error` (with `source()` where there is one) and `Display`. The
`Display` text is exactly the string the `String` error carries today, so the CLI prints the
same lines and the conformance ratchet keeps checking them. Indicative variants:

- server: `Auth` (invalid `<user>:<pass>`), `Key`, `AuthFile`, `Backend`, `Tls`, `Acme`,
  `UserPattern`, `Listen(io::Error)`, `AlreadyStarted`, `NotStarted`.
- client: `Remote { spec, reason }`, `ServerUrl`, `Proxy`, `Auth`, `Tls`, `Header`,
  `Listen(io::Error)`, `Connection` (retries exhausted, or a fatal handshake error such as a
  fingerprint mismatch or a version check failure), `AlreadyStarted`, `NotStarted`.

As implemented, two client variants differ from the sketch: `Remote(String)` instead of
`Remote { spec, reason }`, because the remote errors are three different Go messages, kept
word for word; and no `Header` variant, because headers arrive as pairs and parsing
`--header` is the binary's job.

The `String`-returning functions in the internal crates keep returning `String` for now. Each
public variant wraps one of them at the boundary. Converting the internals is a cleanup that
can come later without touching the API.

### 5. What becomes `pub(crate)`

- `chisel-rs-server`: `Server`, `Config`, `TlsConfig`, `User` and `Error` are public, and
  nothing else is. `acme`, `handshake`, `http`, `session`, `users`, `reverse` and `env` are
  already private modules; their items become `pub(crate)`. `run` and `ServerArgs` move out
  (see §7).
- `chisel-rs-client`: `Client`, `Config`, `TlsConfig` and `Error` are public. `config` and
  `server_url` become private; `run` and `ClientArgs` move out.
- `chisel-rs-core` and `chisel-rs-tunnel` are used across crates, so their items stay `pub`
  but are `#[doc(hidden)]`. Nothing in them is part of the stable API.
- The facade re-exports nothing else. Anything an embedder asks for is a new, reviewed
  addition to `chisel_rs`, not an internal module made public.

### 6. Semver for 0.2

- The stable surface is the `chisel_rs` library: its modules, types, methods, error variants
  that exist, feature names, and the `Display` text of errors (the CLI's output depends on
  it).
- Within 0.2.x, changes are additive only: new methods, new config fields, new error
  variants. `#[non_exhaustive]` on the configs and errors makes those non-breaking. Anything
  else waits for 0.3, which is planned as opt-in extensions anyway.
- The internal crates follow the workspace version, but promise nothing. `chisel-rs` pins them
  exactly.
- Wire behaviour is not an API question. It stays Go's, enforced by the conformance ratchet.
- MSRV stays `rust-version = "1.89"` from the workspace. Raising it in a 0.2.x patch is
  allowed only with a release note, as is usual for 0.x crates.
- CI gains a `cargo semver-checks` job against the last published 0.2 release of `chisel-rs`
  (crs-246).

### 7. One code path: the CLI on the API

`ServerArgs`, `ClientArgs`, the env fallbacks and all process concerns move into the `chisel`
binary (`crates/cli`, behind the `cli` feature). The libraries lose their clap dependency.
The binary then does what `main.go` does:

```text
server: --keygen?            -> chisel_core::keys::generate_key_file, exit (unchanged)
        ServerArgs + env     -> server::Config      (HOST/PORT/AUTH/CHISEL_KEY[_FILE] here)
        Server::new(config)  -> error text and exit code unchanged
        --pid                -> write the pid file
        runtime; install signals (SIGUSR2 stats, interrupt)
        server.start(host, port).await?
        select { server.wait() , interrupt => { server.shutdown(); server.wait() } }
client: ClientArgs + env     -> client::Config      (--hostname -> Host header + server_name; --sni)
        Client::new(config); --pid; runtime; signals
        client.start().await?
        select { client.wait() , interrupt => { client.close(); client.wait() } }
```

Today's `run` functions go away. The binary is the first, and best-tested, embedder: every
conformance test drives the public API. Ordering inside the binary keeps today's order of log
lines and errors (for example the deprecated `--key` warning before key loading, and the pid
file after validation), and the ratchet checks that.

### 8. Docs and example

- `chisel-rs`'s crate docs gain an embedding section, with a server-plus-client doctest that
  binds port `0`, adds a user at run time, waits for `ready()` and shuts down.
- `examples/embed.rs` in `chisel-rs` is built and run by `cargo test --examples` in CI.
- `docs/behaviour.md` gains rows for Go's library API (crs-mkj): `Server.Run/Start/Close/
  GetFingerprint/AddUser/DeleteUser/ResetUsers`, `Client.Run/Start/Ready/Wait/Close`. Each
  is n/a for the black-box suite and points at the Rust method and its test.

## Delivery

Each step below is a separate PR with red/green/refactor commits. Each one leaves the ratchet
green.

1. This record.
2. The server handle (crs-lxw): `Server`, `Config`, `User`, `Error` in `chisel-rs-server`, with unit
   and in-process tests (start on port 0, user management, shutdown/close, `wait` errors).
   `run(ServerArgs)` is rebuilt on top of the handle in the same PR, so there is never a
   second code path.
3. The client handle (crs-00s), the same way: `Client`, `Config`, `Error`, and `run(ClientArgs)` rebuilt
   on top of it.
4. The CLI move (crs-caq): `ServerArgs`, `ClientArgs` and the env fallbacks move to `crates/cli`; the
   `run` functions and the libraries' clap dependency go; `chisel-rs` gets its library target,
   its features and the re-exports; the internal crates get `#[doc(hidden)]` and
   `pub(crate)`.
5. Docs (crs-foa): the compiled example, the behaviour rows for crs-mkj, and the crate descriptions.

## Consequences

- Embedders get Go's API shape with Rust lifecycles and typed errors, from one crate.
- The CLI and the library share one code path, so the conformance suite covers the library.
- Process-wide state remains. Logging goes through `chisel_core::log`, which has one verbosity
  flag and writes Go-format lines to stderr, so two embedded servers with different
  `verbose` settings share the last one set. Go's library has a per-instance logger. A
  per-instance or pluggable logger (for example the `log` or `tracing` facade) is a follow-on (crs-d0y),
  not a 0.2 promise.
- Five workspace crates stay published. The four internal ones are noise on crates.io, but
  they are harmless and are documented as internal.

## Addendum A: per-handle logging (crs-d0y)

Status: accepted (bead crs-d0y). Supersedes the "process-wide state" consequence above for
logging.

**Problem.** Every log line goes through one process-wide verbosity flag and straight to
stderr. Two embedded handles share the flag (the last one started wins), and an embedder can
neither route a handle's lines into its own logging nor tell two handles' lines apart. Go
gives each `Server` and `Client` its own `*cio.Logger` (`share/cio/logger.go:10-58`), with its
own `Info`/`Debug` switches and `SetOutput`.

**Decision.** Each handle owns a logger, built from its config, and passes it explicitly to
everything that logs on its behalf.

- `chisel_rs::log` exports `Record` (`level`, `prefix`, `message`, and `line()`, the Go text
  `<prefix>: <message>`), `Level` (`Info`, `Debug`) and `LogSink`, a cloneable
  `Arc<dyn Fn(&Record) + Send + Sync>` wrapper. All three are `#[non_exhaustive]` where it
  matters, so fields can be added in 0.2.x.
- `server::Config` and `client::Config` gain `log: Option<LogSink>`. `None`, the default,
  writes Go's stamped `server: …` / `client: …` lines to stderr, exactly as today; the CLI
  uses that, so its output, timestamps and `-v` behaviour are unchanged (the ratchet checks
  them). A sink receives that handle's records only. Debug records reach it only when that
  handle's `verbose` is set, as Go's `Debugf` does.
- `verbose` becomes per handle. The process-wide flag (`chisel_core::log::set_verbose`) goes.
- The logger travels explicitly: in the handle, the user index, the ACME manager, the
  server's per-connection options and SSH handler, and the client's connect options and SSH
  handler. A task-local logger was rejected: russh spawns its own session task, where our
  SSH handler callbacks run, and tokio tasks do not inherit task-locals, so lines from inside
  the SSH session would silently fall back to the default.
- No new dependency. Bridging to the `log` or `tracing` facade is a few lines in a sink,
  shown in the crate docs, and leaves the choice of facade (and its version) to the embedder.

**Compatibility.** Additive: one new config field with a default, and a new module. The
process-wide `set_verbose` was internal (`chisel-rs-core` has no stable API).
