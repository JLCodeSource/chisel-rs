package ccrypto

// Key-file format cases for fixtures/keys.json. Go's server loads --keyfile
// content with ssh.ParsePrivateKey (server/server.go), which accepts more than
// the SEC1 "EC PRIVATE KEY" chisel writes. Every key here is derived
// deterministically (or read from testdata) and every expected fingerprint is
// computed by Go.

import (
	"crypto"
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/pem"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/crypto/ssh"
)

func pemString(t *testing.T, typ string, der []byte) string {
	t.Helper()
	return string(pem.EncodeToMemory(&pem.Block{Type: typ, Bytes: der}))
}

// stable returns testdata/<name>.pem, creating it from gen on first use. The
// OpenSSH format embeds random check bytes (and a random salt when encrypted),
// so those files are generated once by Go and committed as inputs.
func stable(t *testing.T, name string, gen func() *pem.Block) string {
	t.Helper()
	path := filepath.Join("testdata", name+".pem")
	if b, err := os.ReadFile(path); err == nil {
		return string(b)
	}
	b := pem.EncodeToMemory(gen())
	if err := os.WriteFile(path, b, 0o644); err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func sshPEM(t *testing.T, name string, key crypto.PrivateKey) string {
	t.Helper()
	return stable(t, name, func() *pem.Block {
		b, err := ssh.MarshalPrivateKey(key, "")
		if err != nil {
			t.Fatal(err)
		}
		return b
	})
}

func pkcs8PEM(t *testing.T, key crypto.PrivateKey) string {
	t.Helper()
	der, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		t.Fatal(err)
	}
	return pemString(t, "PRIVATE KEY", der)
}

func fingerprintOf(t *testing.T, pemText string) string {
	t.Helper()
	s, err := ssh.ParsePrivateKey([]byte(pemText))
	if err != nil {
		t.Fatal(err)
	}
	return FingerprintKey(s.PublicKey())
}

// keyFormatCases returns CLI cases that feed one key in each PEM format to --keyfile.
func keyFormatCases(t *testing.T) []cliCase {
	t.Helper()
	srv := []string{"server", "--host", "127.0.0.1", "--port", "0", "--keyfile", "{dir}/key.pem"}
	ed := ed25519.NewKeyFromSeed(func() []byte { h := sha256.Sum256([]byte("chisel-rs ed25519")); return h[:] }())
	p256, err := GenerateKeyGo119(elliptic.P256(), NewDetermRand([]byte("chisel-rs p256")))
	if err != nil {
		t.Fatal(err)
	}
	p384, err := GenerateKeyGo119(elliptic.P384(), NewDetermRand([]byte("chisel-rs p384")))
	if err != nil {
		t.Fatal(err)
	}
	rsaPEM, err := os.ReadFile(filepath.Join("testdata", "rsa2048.pem"))
	if err != nil {
		t.Fatal(err)
	}
	rawRSA, err := ssh.ParseRawPrivateKey(rsaPEM)
	if err != nil {
		t.Fatal(err)
	}
	rsaKey := rawRSA.(*rsa.PrivateKey)
	sec1 := func(k *ecdsa.PrivateKey) string {
		der, err := x509.MarshalECPrivateKey(k)
		if err != nil {
			t.Fatal(err)
		}
		return pemString(t, "EC PRIVATE KEY", der)
	}
	ok := func(name, note, content string) cliCase {
		return cliCase{Name: name, Note: note, Mode: "server", Args: srv,
			Files:  map[string]string{"key.pem": content},
			Expect: cliExpect{Fingerprint: fingerprintOf(t, content)}}
	}
	fail := func(name, note, content, msg string) cliCase {
		return cliCase{Name: name, Note: note, Mode: "server", Args: srv,
			Files:  map[string]string{"key.pem": content},
			Expect: cliExpect{ErrorContains: msg}}
	}
	encrypted := stable(t, "openssh_ed25519_encrypted", func() *pem.Block {
		b, err := ssh.MarshalPrivateKeyWithPassphrase(ed, "", []byte("hunter2"))
		if err != nil {
			t.Fatal(err)
		}
		return b
	})
	return []cliCase{
		ok("keyfile_sec1_p384", "SEC1 EC PRIVATE KEY on another curve", sec1(p384)),
		ok("keyfile_pkcs8_p256", "", pkcs8PEM(t, p256)),
		ok("keyfile_pkcs8_p384", "", pkcs8PEM(t, p384)),
		ok("keyfile_pkcs8_ed25519", "", pkcs8PEM(t, ed)),
		ok("keyfile_pkcs8_rsa", "", pkcs8PEM(t, rsaKey)),
		ok("keyfile_pkcs1_rsa", "RSA PRIVATE KEY", pemString(t, "RSA PRIVATE KEY", x509.MarshalPKCS1PrivateKey(rsaKey))),
		ok("keyfile_openssh_ed25519", "", sshPEM(t, "openssh_ed25519", ed)),
		ok("keyfile_openssh_p256", "", sshPEM(t, "openssh_p256", p256)),
		ok("keyfile_openssh_p384", "", sshPEM(t, "openssh_p384", p384)),
		ok("keyfile_openssh_rsa", "", sshPEM(t, "openssh_rsa", rsaKey)),
		fail("keyfile_openssh_encrypted", "a passphrase-protected key cannot be used as a host key",
			encrypted, "ssh: this private key is passphrase protected"),
		fail("keyfile_unsupported_pem_type", "any other PEM type is refused by name",
			pemString(t, "CERTIFICATE", []byte("x")), `ssh: unsupported key type "CERTIFICATE"`),
	}
}
