# Container e2e: chisel across isolated networks

Every conformance and e2e test runs on one host's loopback. `e2e/` proves what loopback cannot:
that traffic really crosses network boundaries the client cannot cross by itself. Docker Compose
brings up four isolated bridge networks with a chisel hop between each, and the tests drive the
binaries in the containers from outside. Like `conformance/`, it is a black box: its Go module
imports no chisel package.

## Topology

```text
 edge            transit-a            transit-b            internal
┌────────┐      ┌───────────┐        ┌───────────┐        ┌──────────┐
│ client │─ ─ ─ │  target-a │        │  target-b │        │ target-c │
└───┬────┘      └─────┬─────┘        └─────┬─────┘        └────┬─────┘
    │                 │                    │                   │
    └──── hop1 ───────┘                    │                   │
                      └───── hop2 ─────────┘                   │
                      └───── hop2-go ──────┘                   │
                                           └────── hop3 ───────┘
```

- `client` is on `edge` only. Each hop is on two neighbouring networks (`hop1`: edge and
  transit-a; `hop2` and its Go twin `hop2-go`: transit-a and transit-b; `hop3`: transit-b and
  internal). A target is on one network each: `target-a` (transit-a), `target-b` (transit-b),
  `target-c` (internal).
- The hops are chisel-rs servers with `--extended`, `--reverse` and `--socks5`. `hop2-go` is the
  Go reference server on the plain protocol, for the mixed chains.
- The extension domain is random for each run and passed in
  as `E2E_DOMAIN`; nothing writes one down.
- Every container runs the same image: the Rust and Go binaries and `probe`, a static binary
  that is the targets (a TCP and UDP echo server that names itself in its replies, and an HTTP
  server) and the checks. A check names the target it expects, so a reply from the wrong one fails.

## What it tests

| Test | What it proves |
|---|---|
| `TestNegativeControlTheClientCannotReachATarget` | The client reaches no target directly, by name or by address, while each hop reaches its own neighbour (so the probe works). |
| `TestNegativeControlTheClientSeesOnlyTheFirstHop` | The client reaches `hop1`, and no other hop. |
| `TestForwardThroughOneHop` | A forward remote, TCP and UDP, reaches `target-a` through `hop1`. |
| `TestReverseRemoteThroughOneHop` | An `R:` remote on `hop1` reaches a service in the client, from `hop1` and from `target-a` on another network. |
| `TestSocksThroughOneHop` | SOCKS5 TCP and UDP (`udpsocks`) exit at `hop1`, which resolves the target's name. |
| `TestChainAcrossTwoHops`, `TestChainAcrossThreeHops` | `--chain` (decision 0012) carries TCP and UDP remotes across two and three hops to `target-b` and `target-c`. |
| `TestChainThroughAGoHop` | A Go server in the middle of a `--chain`, on the plain protocol. |
| `TestPlainChainThroughAGoHop` | Go clients chained by SOCKS through `hop1` to the Go hop ([chaining.md](chaining.md), pattern 2). |

The negative control is also checked itself: `make e2e-flat` runs it with `compose.flat.yaml`,
which puts every container on one network, and requires it to fail.

## Running it

Docker with Compose is the only requirement.

```sh
make e2e         # builds the binaries and the probe, then runs the scenarios
make e2e-flat    # the negative control must fail on a flattened topology
```

- The containers are built on `ubuntu:24.04`, the release of CI's runner. The Rust binary links
  the host's glibc, so a host with a newer one needs a newer base: `E2E_BASE_IMAGE=ubuntu:26.04
  make e2e`.
- `E2E_KEEP=1` leaves the containers up afterwards, and `E2E_LOGS=<dir>` says where the containers'
  logs go when a test fails (default `e2e/logs/`).
- The tests skip without `E2E=1`, which the make targets set, so `go test ./...` in `e2e/` is safe
  anywhere.

## CI

`.github/workflows/e2e.yml` runs on pull requests that touch the binaries or the suite, on pushes
to `main` and `dev`, nightly and by hand. Like the other path-filtered workflows it always starts,
and its `E2E gate` job always reports, so the gate can become a required check. The containers'
logs are uploaded as `e2e-container-logs` when the run fails.

## Adding scenarios

A test calls `process(t, "client", name, command)` to start a program in a container (killed and
logged when the test ends), and `must(t, container, argv...)` to run a check. New targets and
networks go in `e2e/compose.yaml`. The VPN and dynamic-mapping scenarios (crs-9hr6.2) build on
this harness.
