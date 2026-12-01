package ccrypto

// Fixture conformance for key derivation: fixtures/keys.json is regenerated
// from the Go implementation and diffed against the committed file. Run
// `UPDATE_FIXTURES=1 go test ./share/ccrypto -run Regenerates` to rewrite it
// after deliberately changing the seed list below. The Rust port is driven
// from the same file (see fixtures/README.md).

import (
	"bufio"
	"bytes"
	"crypto/elliptic"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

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

type cliExpect struct {
	Stdout             *string `json:"stdout,omitempty"`
	StdoutPattern      string  `json:"stdout_pattern,omitempty"`
	File               string  `json:"file,omitempty"`
	FileContent        string  `json:"file_content,omitempty"`
	FileMode           string  `json:"file_mode,omitempty"`
	Fingerprint        string  `json:"fingerprint,omitempty"`
	FingerprintPattern string  `json:"fingerprint_pattern,omitempty"`
	ErrorContains      string  `json:"error_contains,omitempty"`
}

// cliCase drives `chisel server <args>`. "{dir}" in args, env values and
// file names is replaced with a fresh temp directory holding `files`.
// mode "keygen" runs to completion; mode "server" runs until the
// "Fingerprint <fp>" log line (or exit) and is then stopped.
type cliCase struct {
	Name   string            `json:"name"`
	Note   string            `json:"note,omitempty"`
	Mode   string            `json:"mode"`
	Args   []string          `json:"args"`
	Env    map[string]string `json:"env,omitempty"`
	Files  map[string]string `json:"files,omitempty"`
	Expect cliExpect         `json:"expect"`
}

type keysFile struct {
	Schema  string      `json:"schema"`
	Note    string      `json:"note"`
	Vectors []keyVector `json:"vectors"`
	CLI     []cliCase   `json:"cli"`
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
	f.CLI = append(cliCases(f.Vectors[0], f.Vectors[6]), keyFormatCases(t)...)
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(f); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

var keysFixturePath = filepath.Join("..", "..", "..", "..", "fixtures", "keys.json")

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

const (
	randomChiselKey   = "^ck-[A-Za-z0-9+/]{162}$"
	randomFingerprint = "^[A-Za-z0-9+/]{43}=$"
)

func str(s string) *string { return &s }

// cliCases builds the command-line behaviour cases from two vectors:
// a is the primary seed, b a second, different one.
func cliCases(a, b keyVector) []cliCase {
	seedA, seedB := a.Seed, b.Seed
	srv := []string{"server", "--host", "127.0.0.1", "--port", "0"}
	withArgs := func(pre []string, rest ...string) []string {
		return append(append([]string{}, pre...), rest...)
	}
	keyfile := withArgs(srv, "--keyfile")
	return []cliCase{
		{Name: "keygen_stdout_seed", Mode: "keygen",
			Note:   "--keygen - prints the ck- key to stdout with no trailing newline",
			Args:   []string{"server", "--keygen", "-", "--key", seedA},
			Expect: cliExpect{Stdout: str(a.ChiselKey)}},
		{Name: "keygen_stdout_seed_b", Mode: "keygen",
			Args:   []string{"server", "--keygen", "-", "--key", seedB},
			Expect: cliExpect{Stdout: str(b.ChiselKey)}},
		{Name: "keygen_file_seed", Mode: "keygen",
			Note:   "the file holds the same bytes, mode 0600",
			Args:   []string{"server", "--keygen", "{dir}/out.key", "--key", seedA},
			Expect: cliExpect{Stdout: str(""), File: "out.key", FileContent: a.ChiselKey, FileMode: "0600"}},
		{Name: "keygen_random_stdout", Mode: "keygen",
			Note:   "no seed: a fresh random key each run",
			Args:   []string{"server", "--keygen", "-"},
			Expect: cliExpect{StdoutPattern: randomChiselKey}},
		{Name: "keygen_ignores_env_seed", Mode: "keygen",
			Note:   "CHISEL_KEY is applied after the --keygen branch in main.go, so it does not seed --keygen",
			Args:   []string{"server", "--keygen", "-"},
			Env:    map[string]string{"CHISEL_KEY": seedA},
			Expect: cliExpect{StdoutPattern: randomChiselKey}},
		{Name: "server_key_flag", Mode: "server",
			Args:   withArgs(srv, "--key", seedA),
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "server_key_env", Mode: "server",
			Args:   srv,
			Env:    map[string]string{"CHISEL_KEY": seedA},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "server_key_flag_beats_env", Mode: "server",
			Args:   withArgs(srv, "--key", seedA),
			Env:    map[string]string{"CHISEL_KEY": seedB},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "server_no_key_is_random", Mode: "server",
			Args:   srv,
			Expect: cliExpect{FingerprintPattern: randomFingerprint}},
		{Name: "keyfile_pem_file", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/key.pem"),
			Files:  map[string]string{"key.pem": a.PEM},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_chisel_key_file", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/key.ck"),
			Files:  map[string]string{"key.ck": a.ChiselKey},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_inline_chisel_key", Mode: "server",
			Note:   "a value starting with ck- is used as the key itself, not as a path",
			Args:   withArgs(keyfile, a.ChiselKey),
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_env_path", Mode: "server",
			Args:   srv,
			Env:    map[string]string{"CHISEL_KEY_FILE": "{dir}/key.pem"},
			Files:  map[string]string{"key.pem": a.PEM},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_env_inline_chisel_key", Mode: "server",
			Args:   srv,
			Env:    map[string]string{"CHISEL_KEY_FILE": a.ChiselKey},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_flag_beats_env", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/a.pem"),
			Env:    map[string]string{"CHISEL_KEY_FILE": "{dir}/b.pem"},
			Files:  map[string]string{"a.pem": a.PEM, "b.pem": b.PEM},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_beats_key_flag", Mode: "server",
			Note:   "--keyfile wins over --key (which is only logged as deprecated)",
			Args:   withArgs(keyfile, "{dir}/key.pem", "--key", seedB),
			Files:  map[string]string{"key.pem": a.PEM},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_beats_key_env", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/key.pem"),
			Env:    map[string]string{"CHISEL_KEY": seedB},
			Files:  map[string]string{"key.pem": a.PEM},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
		{Name: "keyfile_missing", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/nope.pem"),
			Expect: cliExpect{ErrorContains: "Failed to read key file"}},
		{Name: "keyfile_garbage", Mode: "server",
			Args:   withArgs(keyfile, "{dir}/key.pem"),
			Files:  map[string]string{"key.pem": "not a key\n"},
			Expect: cliExpect{ErrorContains: "Failed to parse key"}},
		{Name: "keyfile_bad_chisel_key", Mode: "server",
			Args:   withArgs(keyfile, "ck-!!!"),
			Expect: cliExpect{ErrorContains: "Invalid chisel key"}},
		{Name: "keyfile_chisel_key_trailing_newline", Mode: "server",
			Note:   "Go's base64 decoder skips \\r and \\n, so a trailing newline is accepted; Rust must not reject it",
			Args:   withArgs(keyfile, "{dir}/key.ck"),
			Files:  map[string]string{"key.ck": a.ChiselKey + "\n"},
			Expect: cliExpect{Fingerprint: a.Fingerprint}},
	}
}

var (
	buildOnce sync.Once
	builtBin  string
	buildErr  error
)

// binName is the file name for the built chisel binary on goos.
func binName(goos string) string {
	if goos == "windows" {
		return "chisel.exe"
	}
	return "chisel"
}

func chiselBin(t *testing.T) string {
	t.Helper()
	if p := os.Getenv("CHISEL_SERVER_BIN"); p != "" {
		return p
	}
	buildOnce.Do(func() {
		dir, err := os.MkdirTemp("", "chisel-bin")
		if err != nil {
			buildErr = err
			return
		}
		builtBin = filepath.Join(dir, binName(runtime.GOOS))
		out, err := exec.Command("go", "build", "-o", builtBin, "../..").CombinedOutput()
		if err != nil {
			buildErr = fmt.Errorf("go build: %v\n%s", err, out)
		}
	})
	if buildErr != nil {
		t.Fatal(buildErr)
	}
	return builtBin
}

var fingerprintLine = regexp.MustCompile(`Fingerprint (\S+)`)

func loadKeysFixture(t *testing.T) keysFile {
	t.Helper()
	b, err := os.ReadFile(keysFixturePath)
	if err != nil {
		t.Fatal(err)
	}
	var f keysFile
	dec := json.NewDecoder(bytes.NewReader(b))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&f); err != nil {
		t.Fatalf("keys.json: %s", err)
	}
	if f.Schema != keysSchema {
		t.Fatalf("schema %q", f.Schema)
	}
	return f
}

// TestFixtureKeysCLI runs every cli case from fixtures/keys.json against the
// chisel binary (CHISEL_SERVER_BIN, default: built from this repo).
func TestFixtureKeysCLI(t *testing.T) {
	f := loadKeysFixture(t)
	if len(f.CLI) == 0 {
		t.Fatal("fixtures/keys.json has no cli cases")
	}
	bin := chiselBin(t)
	for _, c := range f.CLI {
		c := c
		t.Run(c.Name, func(t *testing.T) {
			cmd, dir := prepareCLI(t, bin, c)
			switch c.Mode {
			case "keygen":
				runKeygen(t, cmd, dir, c.Expect)
			case "server":
				runServer(t, cmd, c.Expect)
			default:
				t.Fatalf("unknown mode %q", c.Mode)
			}
		})
	}
}

// prepareCLI writes the case's files into a temp dir, expands "{dir}" and
// builds the command with a clean CHISEL_* environment.
func prepareCLI(t *testing.T, bin string, c cliCase) (*exec.Cmd, string) {
	t.Helper()
	dir := t.TempDir()
	sub := func(s string) string { return strings.ReplaceAll(s, "{dir}", dir) }
	for name, content := range c.Files {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0600); err != nil {
			t.Fatal(err)
		}
	}
	args := make([]string, len(c.Args))
	for i, a := range c.Args {
		args[i] = sub(a)
	}
	var env []string
	for _, e := range os.Environ() {
		if !strings.HasPrefix(e, "CHISEL_") {
			env = append(env, e)
		}
	}
	for k, v := range c.Env {
		env = append(env, k+"="+sub(v))
	}
	cmd := exec.Command(bin, args...)
	cmd.Env = env
	return cmd, dir
}

func runKeygen(t *testing.T, cmd *exec.Cmd, dir string, e cliExpect) {
	t.Helper()
	var stdout, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &stdout, &stderr
	if err := cmd.Run(); err != nil {
		t.Fatalf("%v\n%s", err, stderr.String())
	}
	if e.Stdout != nil && stdout.String() != *e.Stdout {
		t.Fatalf("stdout %q, want %q", stdout.String(), *e.Stdout)
	}
	if e.StdoutPattern != "" && !regexp.MustCompile(e.StdoutPattern).MatchString(stdout.String()) {
		t.Fatalf("stdout %q does not match %s", stdout.String(), e.StdoutPattern)
	}
	if e.File == "" {
		return
	}
	p := filepath.Join(dir, e.File)
	got, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	if string(got) != e.FileContent {
		t.Fatalf("file %q, want %q", got, e.FileContent)
	}
	checkFileMode(t, p, e.FileMode)
}

// checkFileMode asserts the permission bits of p, where the platform has them.
func checkFileMode(t *testing.T, p, want string) {
	t.Helper()
	if !modeCheckApplies(runtime.GOOS) {
		return
	}
	st, err := os.Stat(p)
	if err != nil {
		t.Fatal(err)
	}
	if m := fmt.Sprintf("%04o", st.Mode().Perm()); m != want {
		t.Fatalf("file mode %s, want %s", m, want)
	}
}

// runServer starts the server and waits for its "Fingerprint <fp>" log line
// (or for it to exit with the expected error), then stops it.
func runServer(t *testing.T, cmd *exec.Cmd, e cliExpect) {
	t.Helper()
	out, err := cmd.StderrPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { cmd.Process.Kill(); cmd.Wait() }()
	lines := make(chan string, 64)
	go func() {
		sc := bufio.NewScanner(out)
		for sc.Scan() {
			lines <- sc.Text()
		}
		close(lines)
	}()
	var log []string
	dump := func() string { return strings.Join(log, "\n") }
	timeout := time.After(20 * time.Second)
	for {
		select {
		case l, ok := <-lines:
			if !ok {
				if e.ErrorContains == "" || !strings.Contains(dump(), e.ErrorContains) {
					t.Fatalf("server exited; want error %q; log:\n%s", e.ErrorContains, dump())
				}
				return
			}
			log = append(log, l)
			if m := fingerprintLine.FindStringSubmatch(l); m != nil {
				checkFingerprint(t, m[1], e)
				return
			}
		case <-timeout:
			t.Fatalf("timeout; log:\n%s", dump())
		}
	}
}

func checkFingerprint(t *testing.T, got string, e cliExpect) {
	t.Helper()
	switch {
	case e.Fingerprint != "":
		if got != e.Fingerprint {
			t.Fatalf("fingerprint %q, want %q", got, e.Fingerprint)
		}
	case e.FingerprintPattern != "":
		if !regexp.MustCompile(e.FingerprintPattern).MatchString(got) {
			t.Fatalf("fingerprint %q does not match %s", got, e.FingerprintPattern)
		}
	default:
		t.Fatalf("server started but expected error %q", e.ErrorContains)
	}
}

// modeCheckApplies reports whether file permission bits are meaningful on goos.
func modeCheckApplies(goos string) bool { return goos != "windows" }
