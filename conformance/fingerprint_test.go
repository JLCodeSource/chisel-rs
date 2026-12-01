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
	harness.AssertTunnel(t, srv.Via("--fingerprint", fp))
}

// spawnWithFingerprint starts a client with --fingerprint fp and a throwaway
// forward, without waiting for it to connect.
func spawnWithFingerprint(t *testing.T, srv *harness.Server, fp string) *harness.Proc {
	t.Helper()
	echo := harness.StartEcho(t)
	return harness.SpawnClient(t, srv.Via("--fingerprint", fp), freeRemote(t, echo))
}

func assertFingerprintRejected(t *testing.T, srv *harness.Server, fp string) {
	t.Helper()
	c := spawnWithFingerprint(t, srv, fp)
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

// deprecatedMD5Log is the client's deprecation notice for a legacy MD5
// fingerprint (client/client.go:222-228).
func deprecatedMD5Log(md5fp, sha256fp string) string {
	return fmt.Sprintf("Specified deprecated MD5 fingerprint (%s), please update to the new SHA256 fingerprint: %s", md5fp, sha256fp)
}

// A matching legacy MD5 fingerprint is still verified and connects, and the
// client logs the deprecation text naming the SHA256 replacement (B-066,
// client/client.go:222-228).
// conformance:tags mvp
func TestFingerprintLegacyMD5DeprecationLogged(t *testing.T) {
	kf := harness.KeyGen(t)
	srv := harness.StartServer(t, "--keyfile", kf)
	md5fp := harness.LegacyFingerprint(t, kf)
	c := spawnWithFingerprint(t, srv, md5fp)
	c.WaitLog(t, "Connected", 10*time.Second)
	if want := deprecatedMD5Log(md5fp, srv.Fingerprint(t)); !strings.Contains(c.Logs(), want) {
		t.Fatalf("deprecation notice %q not logged:\n%s", want, c.Logs())
	}
}

// A mismatching legacy MD5 fingerprint still logs the deprecation text and is
// rejected with "Invalid fingerprint (<server md5>)" (client/client.go:222-250).
// conformance:tags mvp
func TestFingerprintLegacyMD5MismatchReportsServerMD5(t *testing.T) {
	kf := harness.KeyGen(t)
	srv := harness.StartServer(t, "--keyfile", kf)
	wrong := harness.LegacyFingerprint(t, harness.KeyGen(t))
	c := spawnWithFingerprint(t, srv, wrong)
	c.WaitLog(t, "Invalid fingerprint ("+harness.LegacyFingerprint(t, kf)+")", 10*time.Second)
	if want := deprecatedMD5Log(wrong, srv.Fingerprint(t)); !strings.Contains(c.Logs(), want) {
		t.Fatalf("deprecation notice %q not logged:\n%s", want, c.Logs())
	}
	if strings.Contains(c.Logs(), "Connected") {
		t.Fatalf("client connected despite fingerprint mismatch:\n%s", c.Logs())
	}
}

// The host-key failure surfaces through the ssh handshake, so the client
// logs it twice (client/client_connect.go:108-120): the bare ssh error, then
// "Connection error: ..." with the same wrapped text.
//
// conformance:tags mvp
func TestFingerprintMismatchLogsHandshakeFailed(t *testing.T) {
	srv := harness.StartServer(t, "--key", "fp-seed")
	other := harness.StartServer(t, "--key", "other-seed")
	c := spawnWithFingerprint(t, srv, other.Fingerprint(t))
	c.WaitLog(t, "Connection error: ssh: handshake failed: Invalid fingerprint (", 10*time.Second)
}
