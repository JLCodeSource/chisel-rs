# The slow lane (crs-44f)

Some behaviours are defaults with long timers (the 25s `--keepalive`). They
are pinned by tests that need real waits, so they stay out of the per-push
ratchet and run in an opt-in lane.

- A slow test is named `TestSlow...`, lives in a `slow_*_test.go` file and
  starts with `harness.RequireSlow(t)`, which skips unless `CHISEL_SLOW=1`.
  A skip is not a pass, so the default ratchet never sees these tests.
- `SLOW=1 make ratchet` (or `make ratchet-slow`) sets `CHISEL_SLOW=1`, runs
  only `^TestSlow` with a 30 minute timeout, writes `conformance/results/slow/<combo>.json`
  and gates it against `conformance/expectations/slow/<combo>.txt`
  (same sorted-file rules; add a test to each combo where it passes).
  `COMBO=` works as usual. The lane logic is `matrix.LaneFor`; every command reads it, with the combos, through `matrix.FromEnv`.
- `slow_*_test.go` files are excluded from the "go-go lists every test" check,
  since go-go's slow tests live in `expectations/slow/`.
- CI: `.github/workflows/nightly.yml` (job `slow`) runs it nightly and on demand.

Prefer a fast proof where one exists, and keep a slow test only if nothing
else observes the default:
- Shortened observation: assert the first default interval (nothing in 20s,
  a ping by 30s) rather than a long cycle.
- Log text: the 5m default `--max-retry-interval` is proved by the clamp log
  (`max-retry-interval (5m0s) raised to ...`) with a larger `--min-retry-interval`.
- `harness.StartFakeServer` is a fake chisel server that counts client pings,
  for client-side timing.

Defaults pinned here (`slow_defaults_test.go`, pf-31as): `CHISEL_SSH_WAIT`
35s, `CHISEL_DIAL_TIMEOUT` 30s (the SOCKS handshake site), the B-109 10s
config timeout, and the B-021 default port 8080. The port test binds
`127.0.0.2:8080` (so a local service on `127.0.0.1:8080` is no obstacle) and
holds `harness.LockFixedPort` (a lock file in the port-claim directory), so
concurrently running combos take turns on the fixed port; the fixed-port guard (`portguard`) allows it by name.
