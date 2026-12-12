# Profile of the TUN VPN's download path (crs-74xw, 2026-12-11)

Why `vpn-tun` downloads slower than it uploads on `lan` (1.3 against 3.2 Gbit/s in the v0.4.1
run), and what was tried. **The goal of 3 Gbit/s download was not met.** What this change ships
is one fix (below); the rest is the finding, handed to crs-obsp (GSO/GRO on the TUN).

All numbers are from GitHub-hosted `ubuntu-24.04` runners (4 vCPU), the Bench-VPN harness of the
`vpn-tun` contender (PR 401), `lan` profile. Single runs on a shared runner swing by up to ±40%.

## Where the time goes

`perf record -a -g` over a 5 s run, and counters in the engine loop (a throwaway build):

- **Not CPU-bound.** The runner is about 39% idle. smoltcp's own work (checksums, dispatch) is
  under 1% of samples. No tokio worker thread is above about 30% of a core; the biggest single
  user is AES-GCM at about 2.5%.
- **The stack always has data to send.** With the socket buffers at 1 MiB the send queue sat at
  its full 1 MiB and about 34 chunks (64 KiB reads) waited behind it. Bytes are not starved on
  the way from the SSH channel to the socket.
- **Sending is paced by the app's acknowledgements.** About 47 000 data packets a second left
  the stack (the 1448-byte segments of about 770 Mbit/s), against about 21 000 acknowledgements a
  second coming back through the TUN, roughly one engine loop per acknowledgement. Each
  packet crosses the engine, an mpsc queue, the TUN writer task and one `write` syscall (the
  kernel runs the app's receive path inside it); each acknowledgement the reverse. The round
  trip through those hops, not smoltcp or its buffers, is what sets the rate.

So the fix is fewer, bigger packets per hop: GSO/GRO on the TUN (crs-obsp), with batched device
reads and writes, not a smoltcp tuning knob.

## What was tried, and what it did

| Change | Download Mbit/s | Kept |
|---|---:|---|
| baseline (`dev`), runs | 746 (perf, 5 s), 1192, 1215 (10 s) | |
| socket buffers 64 KiB to 1 MiB send / 256 KiB receive | 517, 770 (5 s) | no: memory per flow for no gain |
| the above, plus the flow reader reading up to 1 MiB ahead of the socket (byte credit, 64 KiB reads) | 783 (5 s), 468, 1233, 1248 (10 s) | no: no measurable gain |
| the stack waits for room in the device queue instead of dropping | not a throughput change | **yes** |

Upload was 2.0 to 3.8 Gbit/s across all runs of both builds, with no difference beyond the noise.

## What is kept: no drops at a full device queue

`Phy` used to hand smoltcp a transmit token even when the queue to the device was full, and the
packet was dropped (a retransmission timeout for the flow). It now hands out none, and the engine
waits for room (and does not poll on a timer meanwhile, which would spin). A burst bigger than the
queue (256 packets in the CLI) is paced, not lost. Pinned by
`vpn::engine::tests::a_full_device_queue_holds_the_stack_back`.

## Reproducing

Dispatch the Bench-VPN workflow (`vpn-bench`, profiles `lan`) with `build_ref` set to the ref to
measure. `perf` on the runner needs `kernel.perf_event_paranoid=0`; `perf report -f` is needed
when the data file was written by root.
