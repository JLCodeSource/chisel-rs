package conformance_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jpillora/chisel/conformance/harness"
)

// Fingerprint tests: new, no Go e2e original. The client accepts a SHA256
// fingerprint (base64, 44 chars) or the deprecated full MD5 colon form.

func connectsWithFingerprint(t *testing.T, srv *harness.Server, fp string) {
	t.Helper()
	echo := harness.StartEcho(t)
	local := harness.FreePort(t)
	harness.StartClient(t, srv.Via("--fingerprint", fp), fmt.Sprintf("127.0.0.1:%d:%s", local, echo))
	a := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, a, portWait)
	harness.AssertRoundTrip(t, a)
}

func assertFingerprintRejected(t *testing.T, srv *harness.Server, fp string) {
	t.Helper()
	echo := harness.StartEcho(t)
	c := harness.SpawnClient(t, srv.Via("--fingerprint", fp), fmt.Sprintf("%d:%s", harness.FreePort(t), echo))
	c.WaitLog(t, "Invalid fingerprint", 10*time.Second)
	if strings.Contains(c.Logs(), "Connected") {
		t.Fatalf("client connected despite fingerprint mismatch:\n%s", c.Logs())
	}
}

// conformance:tags mvp
func TestFingerprintMatching(t *testing.T) {
	srv := harness.StartServer(t, "--key", "fp-seed")
	connectsWithFingerprint(t, srv, srv.Fingerprint(t))
}

// conformance:tags mvp
func TestFingerprintMismatch(t *testing.T) {
	srv := harness.StartServer(t, "--key", "fp-seed")
	other := harness.StartServer(t, "--key", "other-seed")
	assertFingerprintRejected(t, srv, other.Fingerprint(t))
}

// conformance:tags mvp
func TestFingerprintMatchingKeyFile(t *testing.T) {
	kf := harness.KeyGen(t)
	srv := harness.StartServer(t, "--keyfile", kf)
	again := harness.StartServer(t, "--keyfile", kf)
	if srv.Fingerprint(t) != again.Fingerprint(t) {
		t.Fatal("same keyfile produced different fingerprints")
	}
	connectsWithFingerprint(t, srv, srv.Fingerprint(t))
}

// conformance:tags mvp
func TestFingerprintLegacyMD5Matching(t *testing.T) {
	kf := harness.KeyGen(t)
	srv := harness.StartServer(t, "--keyfile", kf)
	connectsWithFingerprint(t, srv, harness.LegacyFingerprint(t, kf))
}

// conformance:tags mvp
func TestFingerprintLegacyMD5Mismatch(t *testing.T) {
	srv := harness.StartServer(t, "--keyfile", harness.KeyGen(t))
	assertFingerprintRejected(t, srv, harness.LegacyFingerprint(t, harness.KeyGen(t)))
}

// A truncated legacy fingerprint must not verify (prefix match).
// conformance:tags mvp
func TestFingerprintLegacyMD5TruncatedRejected(t *testing.T) {
	kf := harness.KeyGen(t)
	srv := harness.StartServer(t, "--keyfile", kf)
	full := harness.LegacyFingerprint(t, kf)
	assertFingerprintRejected(t, srv, full[:len(full)-3])
}
