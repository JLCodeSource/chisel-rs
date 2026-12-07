package conformance_test

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported (black-box) from test/e2e/udp_test.go, udp_cap_test.go,
// socks_udp_test.go, socks_udp_limits_test.go, socks_udp_transfer_test.go,
// socks_udp_interop_test.go and socks_udp_stress_test.go.
//
// Original cases accounted for:
//   TestUDP                                      -> TestUDPForward
//   TestReverseUDP                               -> TestUDPReverse
//   TestUDPConnCapRecovery                       -> TestUDPConnCapRecovery
//   TestSocksUDP                                 -> TestSocksUDP
//   TestSocksUDPAssociations                     -> TestSocksUDPAssociations
//   TestSocksUDPRejectsUnassociatedAndMalformed… -> same name
//   TestSocksUDPBindFailureKeepsTCP              -> same name
//   TestSocksUDPDisconnectClosesControl(+Repeated)-> TestSocksUDPDisconnectClosesControl (5 reps, not 300)
//   TestSocksUDPAssociationLimit                 -> same name
//   TestSocksUDPDestinationLimit                 -> same name
//   TestSocksUDPPacketSizeLimit                  -> same name
//   TestSocksUDPTransferPort                     -> same name
//   TestSocksUDPSourcePortSurvivesIdle           -> same name
//   TestSocksUDPOverload                         -> TestSocksUDPOverload (bounded, always on)
//   TestSocksUDPThirdPartyClient                 -> TestSocksUDP covers IPv4/domain/IPv6 with
//                                                   the hand-rolled client; the txthinking
//                                                   client is an in-process dependency we avoid.
// Not ported (need in-process SSH/ACL internals): TestSocksUDPChannelACL,
// TestSocksLegacyTCPChannel, TestSocksUDPConcurrentDestinations (covered by the
// destination-limit and overload tests), TestSocksUDPListenerAddresses,
// TestSocksUDPDisabledExit, TestSocksTCPOnly, TestSocksTCPHalfClose and
// BenchmarkSocksUDP.

// udpEnv builds KEY=VALUE entries for the CHISEL_UDP_* tunables.
func udpEnv(maxSize, maxConns, deadline string) []string {
	return []string{
		"CHISEL_UDP_MAX_SIZE=" + maxSize,
		"CHISEL_UDP_MAX_CONNS=" + maxConns,
		"CHISEL_UDP_DEADLINE=" + deadline,
	}
}

// udpServe listens on network/addr and answers every datagram with
// reply(request); a nil reply echoes. Every request is also sent to the
// returned channel (never blocking). Closed on cleanup.
func udpServe(t testing.TB, network, addr string, reply func([]byte) []byte) (*net.UDPAddr, <-chan []byte) {
	t.Helper()
	a, err := net.ResolveUDPAddr(network, addr)
	if err != nil {
		t.Fatal(err)
	}
	c, err := net.ListenUDP(network, a)
	if err != nil {
		if network == "udp6" {
			t.Skipf("IPv6 unavailable: %v", err)
		}
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	observed := make(chan []byte, 8)
	go func() {
		buf := make([]byte, 65535)
		for {
			n, peer, err := c.ReadFromUDP(buf)
			if err != nil {
				return
			}
			req := append([]byte{}, buf[:n]...)
			select {
			case observed <- req:
			default:
			}
			if reply != nil {
				req = reply(req)
			}
			c.WriteToUDP(req, peer)
		}
	}()
	return c.LocalAddr().(*net.UDPAddr), observed
}

func udpEcho(t testing.TB, network, addr string) *net.UDPAddr {
	t.Helper()
	a, _ := udpServe(t, network, addr, nil)
	return a
}

// udpTunnel starts a server and a client carrying one UDP remote. For reverse
// the server is started with --reverse and the remote is prefixed "R:".
// extra server args are appended. env applies to both processes.
func udpTunnel(t testing.TB, env []string, reverse bool, remote string, serverArgs ...string) *harness.Proc {
	t.Helper()
	_, client := udpTunnelProcs(t, env, reverse, remote, serverArgs...)
	return client
}

// udpTunnelProcs is udpTunnel returning the server too.
func udpTunnelProcs(t testing.TB, env []string, reverse bool, remote string, serverArgs ...string) (*harness.Server, *harness.Proc) {
	t.Helper()
	if reverse {
		serverArgs = append([]string{"--reverse"}, serverArgs...)
		remote = "R:" + remote
	}
	srv := harness.StartServerEnv(t, env, serverArgs...)
	return srv, harness.StartClientEnv(t, srv, env, remote)
}

// udpExchange sends msg to addr from a fresh socket (so a new source flow)
// and returns the first reply within timeout.
func udpExchange(t testing.TB, addr, msg string, timeout time.Duration) (string, error) {
	t.Helper()
	conn, err := net.Dial("udp4", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	conn.Write([]byte(msg))
	buf := make([]byte, 128)
	conn.SetReadDeadline(time.Now().Add(timeout))
	n, err := conn.Read(buf)
	return string(buf[:n]), err
}

// udpRoundTripRetry sends msg to inbound until the tunnel (which may still be
// binding its listener) returns want.
func udpRoundTripRetry(t testing.TB, inbound, msg, want string) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		if got, err := udpExchange(t, inbound, msg, 200*time.Millisecond); err == nil && got == want {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("UDP %q did not round-trip to %q via %s", msg, want, inbound)
}

// udp client -> chisel client (UDP listener) -> server -> UDP endpoint, which
// replies with the request doubled.
// conformance:tags parity
func TestUDPForward(t *testing.T) {
	end, _ := udpServe(t, "udp4", "127.0.0.1:0", func(b []byte) []byte { return append(b, b...) })
	inbound := harness.FreePort(t)
	udpTunnel(t, nil, false, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d/udp", inbound, end.Port))
	udpRoundTripRetry(t, fmt.Sprintf("127.0.0.1:%d", inbound), "bazz", "bazzbazz")
}

// conformance:tags parity
func TestUDPReverse(t *testing.T) {
	end := udpEcho(t, "udp4", "127.0.0.1:0")
	inbound := harness.FreePort(t)
	udpTunnel(t, nil, true, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d/udp", inbound, end.Port))
	udpRoundTripRetry(t, fmt.Sprintf("127.0.0.1:%d", inbound), "reverse", "reverse")
}

// With CHISEL_UDP_MAX_CONNS=1 a second source flow is write-only (its reply is
// dropped); once idle flows are swept later flows get read slots again.
// conformance:tags parity
func TestUDPConnCapRecovery(t *testing.T) {
	// The waits are derived from one idle deadline, so they cannot drift apart: a flow's
	// slot is freed capDeadline after its last reply, and a write-only flow is swept by the
	// first packet after capDeadline (sweeps run at most once a second).
	const (
		capDeadline = 2 * time.Second
		listen      = time.Second                        // how long a flow waits for a reply
		stall       = 600 * time.Millisecond             // a scheduling stall before flow 2: well inside capDeadline
		slotFree    = capDeadline + 500*time.Millisecond // flow 1's slot is free again (retry)
		recovered   = capDeadline                        // after flow 2's listen: flow 2 is swept too
	)
	end := udpEcho(t, "udp4", "127.0.0.1:0")
	inbound := harness.FreePort(t)
	udpTunnel(t, udpEnv("", "1", capDeadline.String()), false, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d/udp", inbound, end.Port))
	addr := fmt.Sprintf("127.0.0.1:%d", inbound)
	// Each call uses a fresh source port, i.e. a new flow.
	echo := func(msg string) (string, error) { return udpExchange(t, addr, msg, listen) }
	// The listener may still be binding: retry flow 1 until it is served.
	deadline := time.Now().Add(5*time.Second + slotFree)
	for {
		got, err := echo("one")
		if err == nil && got == "one" {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("flow 1 failed: %q %v", got, err)
		}
		// flow 1's slot must be free again before retrying
		time.Sleep(slotFree)
	}
	// A loaded machine can delay flow 2: the cap must still hold, since flow 1's slot is
	// only freed by its own idle deadline.
	time.Sleep(stall)
	if got, err := echo("two"); err == nil {
		t.Fatalf("flow 2 got a reply (%q) despite the conn cap", got)
	}
	time.Sleep(recovered)
	if got, err := echo("three"); err != nil || got != "three" {
		t.Fatalf("flow 3 did not recover after sweep: %q %v", got, err)
	}
}

// ---- SOCKS5 UDP ASSOCIATE (udpsocks) ----

func socksWireAddress(host string, port int) []byte {
	var b []byte
	if ip := net.ParseIP(host); ip != nil {
		if v4 := ip.To4(); v4 != nil {
			b = append([]byte{1}, v4...)
		} else {
			b = append([]byte{4}, ip.To16()...)
		}
	} else {
		b = append([]byte{3, byte(len(host))}, []byte(host)...)
	}
	return binary.BigEndian.AppendUint16(b, uint16(port))
}

func readSocksWireAddress(r io.Reader) (string, int, error) {
	var atyp [1]byte
	if _, err := io.ReadFull(r, atyp[:]); err != nil {
		return "", 0, err
	}
	n := 0
	switch atyp[0] {
	case 1:
		n = 4
	case 4:
		n = 16
	case 3:
		if _, err := io.ReadFull(r, atyp[:]); err != nil {
			return "", 0, err
		}
		n = int(atyp[0])
	default:
		return "", 0, fmt.Errorf("unexpected SOCKS address type %d", atyp[0])
	}
	b := make([]byte, n+2)
	_, err := io.ReadFull(r, b)
	return net.IP(b[:n]).String(), int(binary.BigEndian.Uint16(b[n:])), err
}

// setupSocksUDP starts a tunnel exposing a udpsocks remote on a fresh shared
// TCP+UDP port and returns "127.0.0.1:port". Forward: the server is the
// SOCKS exit (--socks5). Reverse: the client is the exit and the server
// listens.
//
// The UDP relay binds the TCP listener's port number, but FreePort only knows
// that the TCP side is free. A UDP socket elsewhere on the machine can hold the
// same number, and then the relay is unavailable and every ASSOCIATE is refused
// with reply 1 (crs-ebf). That is the machine, not chisel, so setup waits for the
// relay to say whether it bound, and moves to a fresh port when it did not.
// Tests of an unavailable relay pick their port (startSocksUDP).
func setupSocksUDP(t testing.TB, env []string, reverse bool) string {
	t.Helper()
	const attempts = 5
	for range attempts {
		tun := startSocksUDPTunnel(t, harness.FreePort(t), env, reverse)
		bound, unavailable := "Listening for SOCKS UDP on "+tun.addr, "SOCKS UDP unavailable on "+tun.addr
		waitFor(t, 5*time.Second, "the SOCKS UDP relay to bind or fail", func() bool {
			logs := tun.entry.Logs()
			return strings.Contains(logs, bound) || strings.Contains(logs, unavailable)
		})
		if strings.Contains(tun.entry.Logs(), bound) {
			harness.WaitPort(t, tun.addr, 5*time.Second)
			return tun.addr
		}
		t.Logf("the UDP side of %s is held by another socket; setting up on a fresh port", tun.addr)
		tun.client.Stop()
		tun.server.Stop()
	}
	t.Fatalf("SOCKS UDP relay unavailable on %d fresh ports", attempts)
	return ""
}

// startSocksUDP is setupSocksUDP on a caller-chosen port (for tests that
// occupy it first or need the client process).
func startSocksUDP(t testing.TB, port int, env []string, reverse bool) string {
	t.Helper()
	addr, _ := startSocksUDPProc(t, port, env, reverse)
	return addr
}

func startSocksUDPProc(t testing.TB, port int, env []string, reverse bool) (string, *harness.Proc) {
	t.Helper()
	tun := startSocksUDPTunnel(t, port, env, reverse)
	harness.WaitPort(t, tun.addr, 5*time.Second)
	return tun.addr, tun.client
}

// socksUDPTunnel is a udpsocks remote on addr and the processes carrying it.
type socksUDPTunnel struct {
	addr   string
	server *harness.Server
	client *harness.Proc
	entry  *harness.Proc // the side that listens on addr and holds the UDP relay
}

// startSocksUDPTunnel starts the tunnel for a udpsocks remote on 127.0.0.1:port
// without waiting for its listener.
func startSocksUDPTunnel(t testing.TB, port int, env []string, reverse bool) socksUDPTunnel {
	t.Helper()
	tun := socksUDPTunnel{addr: fmt.Sprintf("127.0.0.1:%d", port)}
	var serverArgs []string
	if !reverse {
		serverArgs = []string{"--socks5"}
	}
	tun.server, tun.client = udpTunnelProcs(t, env, reverse, tun.addr+":udpsocks", serverArgs...)
	tun.entry = tun.client
	if reverse {
		tun.entry = tun.server.Proc
	}
	return tun
}

// socksUDPControl performs a SOCKS5 UDP ASSOCIATE (declaring sourcePort, 0 =
// any) and returns the TCP control connection, the relay address and the
// SOCKS reply code.
func socksUDPControl(t *testing.T, addr string, sourcePort int) (net.Conn, *net.UDPAddr, byte) {
	t.Helper()
	c, err := net.DialTimeout("tcp", addr, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	c.SetDeadline(time.Now().Add(3 * time.Second))
	if _, err := c.Write([]byte{5, 1, 0}); err != nil {
		t.Fatal(err)
	}
	var greeting [2]byte
	if _, err := io.ReadFull(c, greeting[:]); err != nil || greeting != [2]byte{5, 0} {
		t.Fatalf("SOCKS greeting %v: %v", greeting, err)
	}
	if _, err := c.Write(append([]byte{5, 3, 0}, socksWireAddress("0.0.0.0", sourcePort)...)); err != nil {
		t.Fatal(err)
	}
	var reply [3]byte
	if _, err := io.ReadFull(c, reply[:]); err != nil {
		t.Fatal(err)
	}
	host, port, err := readSocksWireAddress(c)
	if err != nil {
		t.Fatal(err)
	}
	c.SetDeadline(time.Time{})
	return c, &net.UDPAddr{IP: net.ParseIP(host), Port: port}, reply[1]
}

func socksUDPClient(t testing.TB, host string) *net.UDPConn {
	t.Helper()
	c, err := net.ListenUDP("udp", &net.UDPAddr{IP: net.ParseIP(host)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close() })
	return c
}

func socksUDPPacket(host string, port int, payload string) []byte {
	return append(append([]byte{0, 0, 0}, socksWireAddress(host, port)...), payload...)
}

func socksUDPRoundTrip(t *testing.T, c *net.UDPConn, relay *net.UDPAddr, host string, port int, payload string) {
	t.Helper()
	if _, err := c.WriteToUDP(socksUDPPacket(host, port, payload), relay); err != nil {
		t.Fatal(err)
	}
	c.SetReadDeadline(time.Now().Add(3 * time.Second))
	buf := make([]byte, 65535)
	n, from, err := c.ReadFromUDP(buf)
	if err != nil {
		t.Fatal(err)
	}
	checkSocksUDPReply(t, buf[:n], from, relay, port, payload)
}

// socksUDPRoundTripRetry is socksUDPRoundTrip for tests that only need the
// datagram to get through: a lost one is re-sent, and a late duplicate reply
// to an earlier payload on c is skipped (harness.UDPRoundTripRetryMatch). Not
// for tests that count datagrams, check that one is dropped, check a limit, or
// compare a source over time: there a re-sent datagram changes what is
// measured, so those keep socksUDPRoundTrip.
func socksUDPRoundTripRetry(t *testing.T, c *net.UDPConn, relay *net.UDPAddr, host string, port int, payload string) {
	t.Helper()
	done := socksUDPPayloadsDone(c)
	late := func(reply []byte) bool {
		if len(reply) < 3 {
			return false
		}
		r := bytes.NewReader(reply[3:])
		if _, _, err := readSocksWireAddress(r); err != nil {
			return false
		}
		b, _ := io.ReadAll(r)
		return done[string(b)]
	}
	reply, from, err := harness.UDPRoundTripRetryMatch(c, relay, socksUDPPacket(host, port, payload), 3*time.Second, 500*time.Millisecond,
		func(reply []byte) bool { return !late(reply) })
	if err != nil {
		t.Fatal(err)
	}
	checkSocksUDPReply(t, reply, from, relay, port, payload)
	done[payload] = true
}

// socksUDPDone records, per client socket, the payloads whose retried round
// trip has completed: a reply carrying one of them later is a late duplicate.
var (
	socksUDPDoneMu sync.Mutex
	socksUDPDone   = map[*net.UDPConn]map[string]bool{}
)

func socksUDPPayloadsDone(c *net.UDPConn) map[string]bool {
	socksUDPDoneMu.Lock()
	defer socksUDPDoneMu.Unlock()
	if socksUDPDone[c] == nil {
		socksUDPDone[c] = map[string]bool{}
	}
	return socksUDPDone[c]
}

// checkSocksUDPReply checks a SOCKS UDP reply: from the relay, a zero RSV/FRAG
// header, the responder's port and the echoed payload.
func checkSocksUDPReply(t *testing.T, reply []byte, from, relay *net.UDPAddr, port int, payload string) {
	t.Helper()
	if from.Port != relay.Port || len(reply) < 3 || !bytes.Equal(reply[:3], []byte{0, 0, 0}) {
		t.Fatalf("invalid UDP relay response: %v from %s", reply, from)
	}
	r := bytes.NewReader(reply[3:])
	_, responsePort, err := readSocksWireAddress(r)
	if err != nil || responsePort != port {
		t.Fatalf("responder port %d, want %d: %v", responsePort, port, err)
	}
	b, _ := io.ReadAll(r)
	if string(b) != payload {
		t.Fatalf("UDP response %q, want %q", b, payload)
	}
}

func socksTCPFetch(t *testing.T, proxyAddr string) {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	go func() {
		if c, err := l.Accept(); err == nil {
			c.Write([]byte("TCP"))
			c.Close()
		}
	}()
	c, err := harness.SocksConnect(proxyAddr, l.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(2 * time.Second))
	if b, err := io.ReadAll(c); err != nil || string(b) != "TCP" {
		t.Fatalf("TCP response %q: %v", b, err)
	}
}

func assertSocksUDPTimeout(t *testing.T, u *net.UDPConn) {
	t.Helper()
	u.SetReadDeadline(time.Now().Add(150 * time.Millisecond))
	_, _, err := u.ReadFromUDP(make([]byte, 65535))
	if e, ok := err.(net.Error); !ok || !e.Timeout() {
		t.Fatalf("expected dropped datagram, got %v", err)
	}
}

func assertSocksUDPDrop(t *testing.T, u *net.UDPConn, relay *net.UDPAddr, packet []byte, observed <-chan []byte) {
	t.Helper()
	if _, err := u.WriteToUDP(packet, relay); err != nil {
		t.Fatal(err)
	}
	select {
	case p := <-observed:
		t.Fatalf("over-limit packet reached the destination: %d bytes", len(p))
	case <-time.After(150 * time.Millisecond):
	}
	assertSocksUDPTimeout(t, u)
}

var bothDirections = []bool{false, true}

// conformance:tags parity
func TestSocksUDP(t *testing.T) {
	for _, reverse := range bothDirections {
		t.Run(fmt.Sprintf("reverse=%t", reverse), func(t *testing.T) {
			addr := setupSocksUDP(t, nil, reverse)
			udp := socksUDPClient(t, "127.0.0.1")
			_, relay, code := socksUDPControl(t, addr, 0)
			if code != 0 || relay.String() != addr {
				t.Fatalf("UDP ASSOCIATE code=%d relay=%s, want %s", code, relay, addr)
			}
			v4 := udpEcho(t, "udp4", "127.0.0.1:0")
			socksUDPRoundTripRetry(t, udp, relay, v4.IP.String(), v4.Port, "IPv4")
			domain := udpEcho(t, "udp", ":0")
			socksUDPRoundTripRetry(t, udp, relay, "localhost", domain.Port, "domain")
			t.Run("IPv6", func(t *testing.T) {
				v6 := udpEcho(t, "udp6", "[::1]:0")
				socksUDPRoundTripRetry(t, udp, relay, "::1", v6.Port, "IPv6")
			})
			// TCP and UDP share the SOCKS port and work concurrently.
			socksTCPFetch(t, addr)
			socksUDPRoundTripRetry(t, udp, relay, v4.IP.String(), v4.Port, "still UDP")
		})
	}
}

// conformance:tags parity
func TestSocksUDPAssociations(t *testing.T) {
	addr := setupSocksUDP(t, nil, false)
	echo := udpEcho(t, "udp4", "127.0.0.1:0")
	u1, u2 := socksUDPClient(t, "127.0.0.1"), socksUDPClient(t, "127.0.0.1")
	c1, relay, code := socksUDPControl(t, addr, 0)
	if code != 0 {
		t.Fatalf("first pending association rejected: %d", code)
	}
	if _, _, code = socksUDPControl(t, addr, 0); code != 1 {
		t.Fatalf("ambiguous pending association accepted: %d", code)
	}
	socksUDPRoundTripRetry(t, u1, relay, echo.IP.String(), echo.Port, "one")
	c2, relay2, code := socksUDPControl(t, addr, 0)
	if code != 0 {
		t.Fatalf("second association rejected after pinning: %d", code)
	}
	if relay.String() != addr || relay2.String() != addr {
		t.Fatalf("associations must share configured UDP port %s, got %s and %s", addr, relay, relay2)
	}
	socksUDPRoundTripRetry(t, u2, relay, echo.IP.String(), echo.Port, "two")
	socksUDPRoundTripRetry(t, u1, relay, echo.IP.String(), echo.Port, "one again")
	if _, _, code = socksUDPControl(t, addr, u1.LocalAddr().(*net.UDPAddr).Port); code != 1 {
		t.Fatalf("conflicting reservation accepted: %d", code)
	}
	c1.Close()
	deadline := time.Now().Add(3 * time.Second)
	for {
		c, _, result := socksUDPControl(t, addr, u1.LocalAddr().(*net.UDPAddr).Port)
		c.Close()
		if result == 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("closed control retained its reservation")
		}
		time.Sleep(10 * time.Millisecond)
	}
	socksUDPRoundTripRetry(t, u2, relay, echo.IP.String(), echo.Port, "surviving association")
	c2.Close()
}

// conformance:tags parity
func TestSocksUDPRejectsUnassociatedAndMalformedPackets(t *testing.T) {
	addr := setupSocksUDP(t, nil, false)
	echo := udpEcho(t, "udp4", "127.0.0.1:0")
	allowed, blocked := socksUDPClient(t, "127.0.0.1"), socksUDPClient(t, "127.0.0.1")
	_, relay, code := socksUDPControl(t, addr, allowed.LocalAddr().(*net.UDPAddr).Port)
	if code != 0 {
		t.Fatalf("declared source port rejected: %d", code)
	}
	packet := socksUDPPacket(echo.IP.String(), echo.Port, "x")
	blocked.WriteToUDP(packet, relay)
	blocked.SetReadDeadline(time.Now().Add(200 * time.Millisecond))
	if _, _, err := blocked.ReadFromUDP(make([]byte, 100)); err == nil {
		t.Fatal("unassociated source received a response")
	}
	for _, invalid := range [][]byte{{0}, {0, 0, 0, 2}, append([]byte{0, 0, 1}, packet[3:]...), append([]byte{1, 0, 0}, packet[3:]...), make([]byte, 10000)} {
		allowed.WriteToUDP(invalid, relay)
	}
	allowed.SetReadDeadline(time.Now().Add(200 * time.Millisecond))
	if _, _, err := allowed.ReadFromUDP(make([]byte, 11000)); err == nil {
		t.Fatal("malformed packet received a response")
	}
	socksUDPRoundTripRetry(t, allowed, relay, echo.IP.String(), echo.Port, "valid after invalid")
}

// A UDP bind failure refuses ASSOCIATE (reply 1) but TCP SOCKS keeps working.
// conformance:tags parity
func TestSocksUDPBindFailureKeepsTCP(t *testing.T) {
	port := harness.FreePort(t)
	blocker, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: port})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { blocker.Close() })
	addr := startSocksUDP(t, port, nil, false)
	if _, _, code := socksUDPControl(t, addr, 0); code != 1 {
		t.Fatalf("UDP bind failure reply %d, want 1", code)
	}
	c, err := harness.SocksConnect(addr, harness.StartEcho(t))
	if err != nil {
		t.Fatal(err)
	}
	c.Close()
}

// When the tunnel's client goes away the server closes the association's
// control connection and releases both the TCP and UDP listen ports.
// conformance:tags parity
func TestSocksUDPDisconnectClosesControl(t *testing.T) {
	for i := range 5 {
		t.Run(strconv.Itoa(i), func(t *testing.T) {
			addr, client := startSocksUDPProc(t, harness.FreePort(t), nil, false)
			control, _, code := socksUDPControl(t, addr, 0)
			if code != 0 {
				t.Fatal(code)
			}
			client.Stop()
			control.SetReadDeadline(time.Now().Add(5 * time.Second))
			if _, err := control.Read(make([]byte, 1)); err != io.EOF {
				t.Fatalf("control did not close on disconnect: %v", err)
			}
			for name, listen := range map[string]func() (io.Closer, error){
				"TCP": func() (io.Closer, error) { return net.Listen("tcp", addr) },
				"UDP": func() (io.Closer, error) { return net.ListenPacket("udp", addr) },
			} {
				deadline := time.Now().Add(5 * time.Second)
				for {
					c, err := listen()
					if err == nil {
						c.Close()
						break
					}
					if time.Now().After(deadline) {
						t.Fatalf("%s port retained: %v", name, err)
					}
					time.Sleep(5 * time.Millisecond)
				}
			}
		})
	}
}

// conformance:tags parity
func TestSocksUDPAssociationLimit(t *testing.T) {
	for _, reverse := range bothDirections {
		for _, limit := range []int{2, 100} {
			t.Run(fmt.Sprintf("reverse=%t/limit=%d", reverse, limit), func(t *testing.T) {
				setting := ""
				if limit != 100 {
					setting = strconv.Itoa(limit)
				}
				addr := setupSocksUDP(t, udpEnv("", setting, ""), reverse)
				echo := udpEcho(t, "udp4", "127.0.0.1:0")
				controls := make([]net.Conn, limit)
				clients := make([]*net.UDPConn, limit)
				var relay *net.UDPAddr
				for i := range controls {
					clients[i] = socksUDPClient(t, "127.0.0.1")
					var code byte
					controls[i], relay, code = socksUDPControl(t, addr, clients[i].LocalAddr().(*net.UDPAddr).Port)
					if code != 0 || relay.String() != addr {
						t.Fatalf("association %d/%d code=%d relay=%s", i+1, limit, code, relay)
					}
				}
				extra := socksUDPClient(t, "127.0.0.1")
				if _, _, code := socksUDPControl(t, addr, extra.LocalAddr().(*net.UDPAddr).Port); code != 1 {
					t.Fatalf("association %d exceeded cap with reply %d", limit+1, code)
				}
				// Exhaustion preserves existing UDP and ordinary CONNECT.
				socksUDPRoundTripRetry(t, clients[0], relay, echo.IP.String(), echo.Port, "at capacity")
				socksTCPFetch(t, addr)
				controls[0].Close()
				deadline := time.Now().Add(3 * time.Second)
				for {
					c, nextRelay, code := socksUDPControl(t, addr, extra.LocalAddr().(*net.UDPAddr).Port)
					if code == 0 {
						socksUDPRoundTripRetry(t, extra, nextRelay, echo.IP.String(), echo.Port, "recovered capacity")
						c.Close()
						break
					}
					c.Close()
					if code != 1 || time.Now().After(deadline) {
						t.Fatalf("association capacity did not recover: code=%d", code)
					}
					time.Sleep(10 * time.Millisecond)
				}
			})
		}
	}
}

// conformance:tags parity
func TestSocksUDPDestinationLimit(t *testing.T) {
	for _, reverse := range bothDirections {
		for _, limit := range []int{2, 100} {
			t.Run(fmt.Sprintf("reverse=%t/limit=%d", reverse, limit), func(t *testing.T) {
				setting := ""
				if limit != 100 {
					setting = strconv.Itoa(limit)
				}
				// No flow may expire while the cap is checked: with an idle deadline far
				// beyond the test, the drop below depends on the cap alone, not on how fast
				// a loaded machine gets from the first round trip to the drop (crs-79a).
				addr := setupSocksUDP(t, udpEnv("", setting, "10m"), reverse)
				u := socksUDPClient(t, "127.0.0.1")
				_, relay, code := socksUDPControl(t, addr, u.LocalAddr().(*net.UDPAddr).Port)
				if code != 0 {
					t.Fatal(code)
				}
				var first *net.UDPAddr
				for i := range limit {
					echo := udpEcho(t, "udp4", "127.0.0.1:0")
					if i == 0 {
						first = echo
					}
					socksUDPRoundTrip(t, u, relay, echo.IP.String(), echo.Port, fmt.Sprintf("destination %d", i))
				}
				blocked, observed := udpServe(t, "udp4", "127.0.0.1:0", nil)
				assertSocksUDPDrop(t, u, relay, socksUDPPacket(blocked.IP.String(), blocked.Port, "x"), observed)
				// Existing flows continue; another association has its own cap.
				socksUDPRoundTrip(t, u, relay, first.IP.String(), first.Port, "existing destination")
				other := socksUDPClient(t, "127.0.0.1")
				_, otherRelay, code := socksUDPControl(t, addr, other.LocalAddr().(*net.UDPAddr).Port)
				if code != 0 {
					t.Fatal(code)
				}
				socksUDPRoundTrip(t, other, otherRelay, blocked.IP.String(), blocked.Port, "independent cap")
			})
		}
		// Expiry frees capacity without replacing the control. One destination fills a cap
		// of one, the drop is checked at once (one round trip and a 300 ms check against a
		// 3 s idle deadline), and then the test waits for the freed capacity to be observable
		// rather than sleeping a fixed margin past the deadline: a loaded machine runs the
		// expiry late, never early.
		t.Run(fmt.Sprintf("reverse=%t/expiry", reverse), func(t *testing.T) {
			const idle = 3 * time.Second
			addr := setupSocksUDP(t, udpEnv("", "1", idle.String()), reverse)
			u := socksUDPClient(t, "127.0.0.1")
			_, relay, code := socksUDPControl(t, addr, u.LocalAddr().(*net.UDPAddr).Port)
			if code != 0 {
				t.Fatal(code)
			}
			echo := udpEcho(t, "udp4", "127.0.0.1:0")
			socksUDPRoundTrip(t, u, relay, echo.IP.String(), echo.Port, "fills the cap")
			blocked, observed := udpServe(t, "udp4", "127.0.0.1:0", nil)
			assertSocksUDPDrop(t, u, relay, socksUDPPacket(blocked.IP.String(), blocked.Port, "x"), observed)
			awaitSocksUDPDelivery(t, u, relay, blocked.IP.String(), blocked.Port, idle+30*time.Second)
		})
	}
}

// awaitSocksUDPDelivery re-sends a datagram to host:port through relay until a reply arrives
// or deadline passes. It is for waiting on an event with no fixed time, such as an idle flow
// expiring and freeing capacity: datagrams sent before the event are dropped, so the first
// reply marks it.
func awaitSocksUDPDelivery(t *testing.T, c *net.UDPConn, relay *net.UDPAddr, host string, port int, deadline time.Duration) {
	t.Helper()
	const payload = "after idle expiry"
	everyReply := func([]byte) bool { return true }
	reply, from, err := harness.UDPRoundTripRetryMatch(c, relay, socksUDPPacket(host, port, payload), deadline, 250*time.Millisecond, everyReply)
	if err != nil {
		t.Fatalf("no datagram reached %s:%d within %s: idle expiry never freed the capacity: %v", host, port, deadline, err)
	}
	checkSocksUDPReply(t, reply, from, relay, port, payload)
}

// conformance:tags parity
func TestSocksUDPPacketSizeLimit(t *testing.T) {
	for _, reverse := range bothDirections {
		for _, tc := range []struct {
			name, setting, network, address string
			limit                           int
		}{
			{"small", "64", "udp4", "127.0.0.1:0", 64},
			{"default", "", "udp4", "127.0.0.1:0", 9012},
			{"IPv6", "64", "udp6", "[::1]:0", 64},
			{"clamped", strconv.Itoa(7 * 10000), "udp4", "127.0.0.1:0", 65507},
		} {
			t.Run(fmt.Sprintf("reverse=%t/%s", reverse, tc.name), func(t *testing.T) {
				if tc.limit == 65507 {
					probe := socksUDPClient(t, "127.0.0.1")
					_, err := probe.WriteToUDP(make([]byte, tc.limit), probe.LocalAddr().(*net.UDPAddr))
					if errors.Is(err, syscall.EMSGSIZE) {
						t.Skipf("OS cannot send a %d-byte UDP datagram: %v", tc.limit, err)
					}
				}
				// The endpoint replies one byte over the limit to the
				// "oversized reply" request; every request is observed.
				var endpoint *net.UDPAddr
				endpoint, observed := udpServe(t, tc.network, tc.address, func(req []byte) []byte {
					if string(req) == "oversized reply" {
						hdr := 3 + len(socksWireAddress(endpoint.IP.String(), endpoint.Port))
						return bytes.Repeat([]byte{'y'}, tc.limit-hdr+1)
					}
					return req
				})
				addr := setupSocksUDP(t, udpEnv(tc.setting, "", ""), reverse)
				u := socksUDPClient(t, "127.0.0.1")
				_, relay, code := socksUDPControl(t, addr, u.LocalAddr().(*net.UDPAddr).Port)
				if code != 0 {
					t.Fatal(code)
				}
				header := socksUDPPacket(endpoint.IP.String(), endpoint.Port, "")
				boundary := bytes.Repeat([]byte{'x'}, tc.limit-len(header))
				socksUDPRoundTrip(t, u, relay, endpoint.IP.String(), endpoint.Port, string(boundary))
				<-observed
				if tc.limit < 65507 {
					assertSocksUDPDrop(t, u, relay, append(append([]byte{}, header...), append(boundary, 'x')...), observed)
				}
				if _, err := u.WriteToUDP(socksUDPPacket(endpoint.IP.String(), endpoint.Port, "oversized reply"), relay); err != nil {
					t.Fatal(err)
				}
				select {
				case <-observed:
				case <-time.After(2 * time.Second):
					t.Fatal("reply-size probe did not reach endpoint")
				}
				assertSocksUDPTimeout(t, u)
				socksUDPRoundTrip(t, u, relay, endpoint.IP.String(), endpoint.Port, "valid after oversized packets")
			})
		}
	}
}

// TFTP-style transfer: the request goes to one server port, DATA comes back
// from a new transfer port, ACKs go to that port from the same exit socket.
// Two associations must keep isolated exit sockets.
// conformance:tags parity
func TestSocksUDPTransferPort(t *testing.T) {
	for _, reverse := range bothDirections {
		for _, kind := range []string{"udp4", "udp6", "different-IP"} {
			t.Run(fmt.Sprintf("reverse=%t/%s", reverse, kind), func(t *testing.T) {
				network, host := kind, "127.0.0.1"
				if kind == "different-IP" {
					network = "udp4"
				}
				if network == "udp6" {
					host = "::1"
				}
				listen := func() *net.UDPConn {
					c, err := net.ListenUDP(network, &net.UDPAddr{IP: net.ParseIP(host)})
					if err != nil {
						if network == "udp6" || errors.Is(err, syscall.EADDRNOTAVAIL) {
							t.Skipf("address unavailable: %v", err)
						}
						t.Fatal(err)
					}
					t.Cleanup(func() { c.Close() })
					return c
				}
				service := listen()
				if kind == "different-IP" {
					host = "127.0.0.2"
				}
				transfer := listen()
				serviceAddr := service.LocalAddr().(*net.UDPAddr)
				transferAddr := transfer.LocalAddr().(*net.UDPAddr)
				proxyAddr := setupSocksUDP(t, nil, reverse)
				clients := [2]*net.UDPConn{}
				relays := [2]*net.UDPAddr{}
				peers := [2]*net.UDPAddr{}
				read := func(c *net.UDPConn, want []byte) *net.UDPAddr {
					t.Helper()
					c.SetReadDeadline(time.Now().Add(3 * time.Second))
					buf := make([]byte, 1024)
					n, from, err := c.ReadFromUDP(buf)
					if err != nil || !bytes.Equal(buf[:n], want) {
						t.Fatalf("datagram %x, want %x: %v", buf[:n], want, err)
					}
					return from
				}
				request := func(i int, to *net.UDPAddr, data []byte) {
					t.Helper()
					if _, err := clients[i].WriteToUDP(socksUDPPacket(to.IP.String(), to.Port, string(data)), relays[i]); err != nil {
						t.Fatal(err)
					}
				}
				rrq := []byte("\x00\x01test\x00octet\x00")
				for i := range clients {
					clients[i] = socksUDPClient(t, "127.0.0.1")
					_, relay, code := socksUDPControl(t, proxyAddr, clients[i].LocalAddr().(*net.UDPAddr).Port)
					if code != 0 {
						t.Fatalf("ASSOCIATE failed: %d", code)
					}
					relays[i] = relay
					request(i, serviceAddr, rrq)
					peers[i] = read(service, rrq)
				}
				if peers[0].String() == peers[1].String() {
					t.Fatal("associations share an exit source socket")
				}
				for block := uint16(1); block <= 2; block++ {
					data := binary.BigEndian.AppendUint16([]byte{0, 3}, block)
					if block == 1 {
						data = append(data, bytes.Repeat([]byte{'x'}, 512)...)
					} else {
						data = append(data, 'y')
					}
					for i := range clients {
						if _, err := transfer.WriteToUDP(data, peers[i]); err != nil {
							t.Fatal(err)
						}
						clients[i].SetReadDeadline(time.Now().Add(3 * time.Second))
						buf := make([]byte, 1024)
						n, relay, err := clients[i].ReadFromUDP(buf)
						if err != nil {
							t.Fatalf("DATA block %d reply from new server port: %v", block, err)
						}
						if relay.String() != relays[i].String() || n < 3 || !bytes.Equal(buf[:3], []byte{0, 0, 0}) {
							t.Fatalf("invalid relay packet from %s: %x", relay, buf[:n])
						}
						r := bytes.NewReader(buf[3:n])
						h, p, err := readSocksWireAddress(r)
						if err != nil || h != transferAddr.IP.String() || p != transferAddr.Port {
							t.Fatalf("reply source %s:%d, want %s: %v", h, p, transferAddr, err)
						}
						if payload, _ := io.ReadAll(r); !bytes.Equal(payload, data) {
							t.Fatalf("wrong DATA block: %x", payload)
						}
						ack := binary.BigEndian.AppendUint16([]byte{0, 4}, block)
						request(i, &net.UDPAddr{IP: net.ParseIP(h), Port: p}, ack)
						if peer := read(transfer, ack); peer.String() != peers[i].String() {
							t.Fatalf("source changed during transfer: %s -> %s", peers[i], peer)
						}
					}
				}
			})
		}
	}
}

// conformance:tags parity
func TestSocksUDPSourcePortSurvivesIdle(t *testing.T) {
	for _, reverse := range bothDirections {
		t.Run(fmt.Sprintf("reverse=%t", reverse), func(t *testing.T) {
			addr := setupSocksUDP(t, udpEnv("", "", "50ms"), reverse)
			client := socksUDPClient(t, "127.0.0.1")
			service := socksUDPClient(t, "127.0.0.1")
			_, relay, code := socksUDPControl(t, addr, 0)
			if code != 0 {
				t.Fatal(code)
			}
			to := service.LocalAddr().(*net.UDPAddr)
			probe := func() *net.UDPAddr {
				if _, err := client.WriteToUDP(socksUDPPacket(to.IP.String(), to.Port, "x"), relay); err != nil {
					t.Fatal(err)
				}
				service.SetReadDeadline(time.Now().Add(3 * time.Second))
				_, peer, err := service.ReadFromUDP(make([]byte, 32))
				if err != nil {
					t.Fatal(err)
				}
				return peer
			}
			before := probe()
			time.Sleep(200 * time.Millisecond)
			if after := probe(); after.String() != before.String() {
				t.Fatalf("idle expiration changed source: %s -> %s", before, after)
			}
		})
	}
}

// A bounded burst through an association must not corrupt or duplicate
// datagrams, block an unrelated association, or leave the association
// unusable. Loss is host dependent and is not asserted. The unrelated
// association must answer while the flood is still running (see
// harness.QuietRoundTrips), re-sending only to cover lost datagrams.
// conformance:tags parity
func TestSocksUDPOverload(t *testing.T) {
	for _, reverse := range bothDirections {
		t.Run(fmt.Sprintf("reverse=%t", reverse), func(t *testing.T) {
			const packets, size = 3000, 1200
			const quietWindow, quietResend, floodCap = 10 * time.Second, 250 * time.Millisecond, 10 * time.Second
			addr := setupSocksUDP(t, nil, reverse)
			echo := udpEcho(t, "udp4", "127.0.0.1:0")
			quietEcho := udpEcho(t, "udp4", "127.0.0.1:0")
			assoc := func(dest *net.UDPAddr) (*net.UDPConn, *net.UDPAddr) {
				u := socksUDPClient(t, "127.0.0.1")
				_, relay, code := socksUDPControl(t, addr, u.LocalAddr().(*net.UDPAddr).Port)
				if code != 0 {
					t.Fatal(code)
				}
				socksUDPRoundTrip(t, u, relay, dest.IP.String(), dest.Port, "warmup")
				return u, relay
			}
			c, relay := assoc(echo)
			quiet, quietRelay := assoc(quietEcho)
			hdrLen := len(socksUDPPacket(echo.IP.String(), echo.Port, ""))
			var sendingDone atomic.Bool
			var sent atomic.Uint64 // sequence numbers handed to the relay so far
			type result struct {
				received, duplicate int
				err                 error
			}
			results := make(chan result, 1)
			go func() {
				buf := make([]byte, size+hdrLen+64)
				seen := make(map[uint64]bool)
				var r result
				for {
					c.SetReadDeadline(time.Now().Add(300 * time.Millisecond))
					n, _, err := c.ReadFromUDP(buf)
					if e, ok := err.(net.Error); ok && e.Timeout() {
						if sendingDone.Load() {
							results <- r
							return
						}
						continue
					}
					if err != nil || n != hdrLen+size {
						r.err = fmt.Errorf("overload reply n=%d: %v", n, err)
						results <- r
						return
					}
					body := buf[hdrLen:n]
					seq := binary.BigEndian.Uint64(body[:8])
					if string(body) == "warmup" || seq >= sent.Load() || !bytes.Equal(body[8:], bytes.Repeat([]byte{'x'}, size-8)) {
						r.err = fmt.Errorf("corrupted overload reply seq=%d", seq)
						results <- r
						return
					}
					if seen[seq] {
						r.duplicate++
						continue
					}
					seen[seq] = true
					r.received++
				}
			}()
			// The flood keeps running until the quiet association has finished
			// its round trips (or floodCap passes), so each quiet reply is
			// proven to arrive while the overload is happening.
			quietDone := make(chan error, 1)
			var quietFinished atomic.Bool
			go func() {
				pkt := socksUDPPacket(quietEcho.IP.String(), quietEcho.Port, "unrelated client")
				quietDone <- harness.QuietRoundTrips(quiet, quietRelay, pkt, 10, quietWindow, quietResend, func() bool { return !sendingDone.Load() })
				quietFinished.Store(true)
			}()
			payload := bytes.Repeat([]byte{'x'}, size)
			floodEnd := time.Now().Add(floodCap)
			for seq := uint64(0); seq < packets || (!quietFinished.Load() && time.Now().Before(floodEnd)); seq++ {
				binary.BigEndian.PutUint64(payload[:8], seq)
				sent.Store(seq + 1)
				if _, err := c.WriteToUDP(socksUDPPacket(echo.IP.String(), echo.Port, string(payload)), relay); err != nil {
					t.Fatalf("overload send %d: %v", seq, err)
				}
			}
			sendingDone.Store(true)
			r := <-results
			if r.err != nil || r.duplicate != 0 || r.received == 0 {
				t.Fatalf("invalid overload results: received=%d duplicates=%d err=%v", r.received, r.duplicate, r.err)
			}
			if err := <-quietDone; err != nil {
				t.Fatalf("overload blocked unrelated association: %v", err)
			}
			// The reader goroutine has exited; the association must recover.
			socksUDPRoundTrip(t, c, relay, echo.IP.String(), echo.Port, "after overload")
			t.Logf("sent=%d received=%d", sent.Load(), r.received)
		})
	}
}

// A udpsocks remote whose exit has no --socks5: the channel is refused, the
// UDP ASSOCIATE reply is "connection not allowed" (2) and the entry logs
// Go's info line (share/tunnel/socks_proxy.go:267).
// conformance:tags parity
func TestSocksUDPChannelUnavailableLogsReason(t *testing.T) {
	port := harness.FreePort(t)
	addr := fmt.Sprintf("127.0.0.1:%d", port)
	client := udpTunnel(t, nil, false, addr+":udpsocks")
	harness.WaitPort(t, addr, 5*time.Second)
	if _, _, code := socksUDPControl(t, addr, 0); code != 2 {
		t.Fatalf("UDP ASSOCIATE reply %d, want 2", code)
	}
	client.WaitLog(t, "SOCKS UDP channel unavailable: ssh: rejected: administratively prohibited (\"SOCKS5 is not enabled\") (UDP requires support on both Chisel peers)", 5*time.Second)
}

// The same for a TCP CONNECT through a udpsocks remote (socks_proxy.go:269).
// conformance:tags parity
func TestSocksTCPChannelUnavailableLogsReason(t *testing.T) {
	port := harness.FreePort(t)
	addr := fmt.Sprintf("127.0.0.1:%d", port)
	client := udpTunnel(t, nil, false, addr+":udpsocks")
	harness.WaitPort(t, addr, 5*time.Second)
	if c, err := harness.SocksConnect(addr, harness.StartEcho(t)); err == nil {
		c.Close()
		t.Fatal("SOCKS CONNECT succeeded although the server has no --socks5")
	}
	client.WaitLog(t, "SOCKS TCP channel unavailable: ssh: rejected: administratively prohibited (\"SOCKS5 is not enabled\")", 5*time.Second)
}

// The entry announces its UDP relay at info level (socks_proxy.go:50).
// conformance:tags parity
func TestSocksUDPLogsListening(t *testing.T) {
	port := harness.FreePort(t)
	_, client := startSocksUDPProc(t, port, nil, false)
	client.WaitLog(t, fmt.Sprintf("Listening for SOCKS UDP on 127.0.0.1:%d", port), 5*time.Second)
}
