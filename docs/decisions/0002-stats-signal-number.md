# 0002: Which signal triggers the stats line

Status: accepted (bead pf-swxg).

## Context

Go chisel logs `received SIGUSR2, go-routines: N, go-memory-usage: X` on a signal, but
`share/cos/signal.go:20` (in `upstream/chisel/`) registers the hard-coded number `0x1f`, not `syscall.SIGUSR2`.
`0x1f` is SIGUSR2 on darwin/BSD but **SIGSYS on Linux** (SIGUSR2 is 12 there). On Linux a real
`kill -USR2` therefore never reaches the handler and kills the Go process with its default
action. The conformance tests (`conformance/signals_test.go`, `goStatsSignal`) send `0x1f`,
the only thing the Go binary reacts to on every platform. Rust listens for the real SIGUSR2
(`crates/core/src/signal.rs`), so on Linux the Rust binary ignores `0x1f` and these tests
fail against it.

## Decision

Parity means "what an operator can observe with Go". On Linux a Go operator who sends 31
gets the stats line; one who sends USR2 gets a dead process. We keep the stats line on **both**:

* Rust keeps handling real SIGUSR2 (the documented intent, and what the help text says).
* Rust **also** handles signal number `0x1f` where that differs from SIGUSR2 (SIGSYS on Linux),
  so the same conformance tests pass against it. Rust does not copy the Go quirk of dying on
  SIGUSR2.

No behaviour is changed in this decision's PR (documentation only); the Rust change is tracked
in bead pf-ps7f.

## Consequences

`TestServerStatsSignalLogsStats` / `TestClientStatsSignalLogsStats` can be added to the
`*-rust` expectation files once Rust handles `0x1f`. B-133 in `behaviour.md` records this.
