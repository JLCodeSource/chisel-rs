package harness

import (
	"crypto/x509"
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"golang.org/x/crypto/ssh"
)

const chiselKeyPrefix = "ck-"

// KeyGen runs `chisel server --keygen <file>` and returns the new key file.
func KeyGen(t testing.TB) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "chisel.key")
	p := SpawnServer(t, "--keygen", path)
	if code := p.WaitExit(t, 10*time.Second); code != 0 {
		t.Fatalf("keygen exited %d:\n%s", code, p.Logs())
	}
	return path
}

// LegacyFingerprint computes the deprecated MD5 colon-separated fingerprint
// of the public half of a chisel key file.
func LegacyFingerprint(t testing.TB, keyFile string) string {
	t.Helper()
	raw, err := os.ReadFile(keyFile)
	if err != nil {
		t.Fatal(err)
	}
	der, err := base64.RawStdEncoding.DecodeString(strings.TrimPrefix(strings.TrimSpace(string(raw)), chiselKeyPrefix))
	if err != nil {
		t.Fatalf("decode chisel key: %v", err)
	}
	priv, err := x509.ParseECPrivateKey(der)
	if err != nil {
		t.Fatalf("parse chisel key: %v", err)
	}
	pub, err := ssh.NewPublicKey(&priv.PublicKey)
	if err != nil {
		t.Fatal(err)
	}
	return ssh.FingerprintLegacyMD5(pub)
}
