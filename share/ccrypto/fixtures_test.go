package ccrypto

// Fixture conformance for key derivation: fixtures/keys.json is regenerated
// from the Go implementation and diffed against the committed file. Run
// `UPDATE_FIXTURES=1 go test ./share/ccrypto -run Regenerates` to rewrite it
// after deliberately changing the seed list below. The Rust port is driven
// from the same file (see fixtures/README.md).

import (
	"bytes"
	"crypto/elliptic"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"
)

const keysSchema = "chisel-rs/keys/v1"

// seedSpec is the input to the generator. Seeds are given as Go strings; the
// fixture records them as hex so that no JSON/UTF-8 normalisation can alter
// the bytes that are hashed.
type seedSpec struct {
	name, note, seed string
}

var seedSpecs = []seedSpec{
	{"ascii", "", "chisel"},
	{"ascii_short", "", "a"},
	{"ascii_sentence", "", "correct horse battery staple"},
	{"digits", "", "1234567890"},
	{"whitespace", "leading and trailing spaces are significant", "  spaced seed  "},
	{"newline", "a trailing newline is part of the seed", "seed\n"},
	{"unicode_2byte", "", "pässwörd"},
	{"unicode_cjk", "", "密码种子"},
	{"unicode_emoji", "4-byte UTF-8 sequence", "key🔑seed"},
	{"nul_byte", "embedded NUL: seeds are byte strings", "a\x00b"},
	{"long_1k", "1024 bytes", strings.Repeat("0123456789abcdef", 64)},
	{"long_64k", "65536 bytes", strings.Repeat("The quick brown fox jumps over the lazy dog. ", 1500)[:65536]},
}

type keyVector struct {
	Name           string `json:"name"`
	Note           string `json:"note,omitempty"`
	SeedHex        string `json:"seed_hex"`
	Seed           string `json:"seed,omitempty"`
	RandHex        string `json:"determ_rand_hex"`
	PrivateScalar  string `json:"private_scalar_hex"`
	PublicPointHex string `json:"public_point_hex"`
	PEM            string `json:"pem"`
	ChiselKey      string `json:"chisel_key"`
	PublicKey      string `json:"public_key"`
	Fingerprint    string `json:"fingerprint"`
}

type keysFile struct {
	Schema  string      `json:"schema"`
	Note    string      `json:"note"`
	Vectors []keyVector `json:"vectors"`
}

func makeVector(t *testing.T, s seedSpec) keyVector {
	t.Helper()
	priv, err := GenerateKeyGo119(elliptic.P256(), NewDetermRand([]byte(s.seed)))
	if err != nil {
		t.Fatal(err)
	}
	pem, err := Seed2PEM(s.seed)
	if err != nil {
		t.Fatal(err)
	}
	ck, err := seed2ChiselKey(s.seed)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.ParsePrivateKey(pem)
	if err != nil {
		t.Fatal(err)
	}
	rnd := make([]byte, 64)
	NewDetermRand([]byte(s.seed)).Read(rnd)
	v := keyVector{
		Name:           s.name,
		Note:           s.note,
		SeedHex:        hex.EncodeToString([]byte(s.seed)),
		RandHex:        hex.EncodeToString(rnd),
		PrivateScalar:  hex.EncodeToString(priv.D.Bytes()),
		PublicPointHex: hex.EncodeToString(elliptic.Marshal(elliptic.P256(), priv.X, priv.Y)),
		PEM:            string(pem),
		ChiselKey:      string(ck),
		PublicKey:      strings.TrimSpace(string(ssh.MarshalAuthorizedKey(signer.PublicKey()))),
		Fingerprint:    FingerprintKey(signer.PublicKey()),
	}
	if isPrintable(s.seed) {
		v.Seed = s.seed
	}
	return v
}

func isPrintable(s string) bool {
	for _, r := range s {
		if r < 0x20 || r == 0x7f {
			return false
		}
	}
	return len(s) <= 64
}

func generateKeys(t *testing.T) []byte {
	t.Helper()
	f := keysFile{
		Schema: keysSchema,
		Note: "Generated from Go (share/ccrypto) by TestFixtureKeysRegenerates; do not edit by hand. " +
			"An empty seed is not deterministic (Go uses crypto/rand), so it has no vector.",
	}
	for _, s := range seedSpecs {
		f.Vectors = append(f.Vectors, makeVector(t, s))
	}
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(f); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

var keysFixturePath = filepath.Join("..", "..", "fixtures", "keys.json")

func TestFixtureKeysRegenerates(t *testing.T) {
	want := generateKeys(t)
	if os.Getenv("UPDATE_FIXTURES") != "" {
		if err := os.WriteFile(keysFixturePath, want, 0644); err != nil {
			t.Fatal(err)
		}
		return
	}
	got, err := os.ReadFile(keysFixturePath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("fixtures/keys.json is stale; regenerate with UPDATE_FIXTURES=1 go test ./share/ccrypto -run Regenerates")
	}
}
