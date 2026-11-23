package conformance_test

import (
	"fmt"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// Ported from test/e2e/env_key_test.go.

// conformance:tags mvp
func TestChiselKeyEnvironmentVariable(t *testing.T) {
	file := harness.StartAppendServer(t)
	local := harness.FreePort(t)
	srv := harness.StartServerEnv(t, []string{"CHISEL_KEY=test-key-value"})
	harness.StartClient(t, srv, fmt.Sprintf("%d:%s", local, file.Port))
	harness.WaitPort(t, fmt.Sprintf("127.0.0.1:%d", local), portWait)
	if got := harness.Post(t, fmt.Sprintf("http://localhost:%d", local), "env-key-test"); got != "env-key-test!" {
		t.Fatalf("expected exclamation mark added, got: %s", got)
	}
}

// Same key value gives the same fingerprint, whether it arrives via the
// --key flag or the CHISEL_KEY environment variable.
// conformance:tags mvp
func TestChiselKeyEnvironmentVariableConsistency(t *testing.T) {
	const key = "consistency-test-key"
	s1 := harness.StartServer(t, "--key", key)
	s2 := harness.StartServer(t, "--key", key)
	s3 := harness.StartServerEnv(t, []string{"CHISEL_KEY=" + key})
	fp := s1.Fingerprint(t)
	for name, s := range map[string]*harness.Server{"second --key": s2, "CHISEL_KEY": s3} {
		if got := s.Fingerprint(t); got != fp {
			t.Fatalf("%s: fingerprint %s != %s", name, got, fp)
		}
	}
}

// conformance:tags mvp
func TestChiselKeyDifferentKeysDifferentFingerprints(t *testing.T) {
	a := harness.StartServer(t, "--key", "key-one")
	b := harness.StartServer(t, "--key", "key-two")
	if a.Fingerprint(t) == b.Fingerprint(t) {
		t.Fatal("different keys produced the same fingerprint")
	}
}

// With no key configured the server generates a random one per run.
// conformance:tags mvp
func TestNoKeyGeneratesRandomFingerprint(t *testing.T) {
	a := harness.StartServer(t)
	b := harness.StartServer(t)
	if a.Fingerprint(t) == b.Fingerprint(t) {
		t.Fatal("two keyless servers shared a fingerprint")
	}
}

// The --key flag takes precedence over CHISEL_KEY.
// conformance:tags mvp
func TestChiselKeyFlagOverridesEnvironment(t *testing.T) {
	flag := harness.StartServer(t, "--key", "from-flag")
	both := harness.StartServerEnv(t, []string{"CHISEL_KEY=from-env"}, "--key", "from-flag")
	if flag.Fingerprint(t) != both.Fingerprint(t) {
		t.Fatal("--key did not override CHISEL_KEY")
	}
}
