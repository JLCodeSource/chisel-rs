package tunnel

// Fixture conformance for the UDP framing: fixtures/udp.json holds the exact
// bytes the gob encoder writes for udpPacket streams (udp.go). Run
// `UPDATE_FIXTURES=1 go test ./share/tunnel -run UDPFrames` to rewrite it
// after deliberately changing the stream list below. The Rust port is driven
// from the same file (see fixtures/README.md).

import (
	"bytes"
	"encoding/gob"
	"encoding/hex"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"testing"
)

const udpFramesSchema = "chisel-rs/udp-frames/v1"

var udpFramesPath = filepath.Join("..", "..", "..", "..", "fixtures", "udp.json")

type udpFramePacket struct {
	Src        string `json:"src"`
	PayloadHex string `json:"payload_hex"`
	FrameHex   string `json:"frame_hex"`
}

type udpFrameStream struct {
	Name      string           `json:"name"`
	Note      string           `json:"note,omitempty"`
	Packets   []udpFramePacket `json:"packets"`
	StreamHex string           `json:"stream_hex"`
}

type udpFramesFile struct {
	Schema  string           `json:"schema"`
	Note    string           `json:"note"`
	Streams []udpFrameStream `json:"streams"`
}

type udpSpecPacket struct {
	src     string
	payload []byte
}

type udpStreamSpec struct {
	name, note string
	packets    []udpSpecPacket
}

func patterned(n int) []byte {
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(i * 7)
	}
	return b
}

var udpStreamSpecs = []udpStreamSpec{
	{"single_ipv4", "the first frame carries the gob type definition for udpPacket", []udpSpecPacket{
		{"127.0.0.1:5353", []byte("hello")},
	}},
	{"single_ipv6", "IPv6 sources use the bracketed host:port form", []udpSpecPacket{
		{"[::1]:5353", []byte("hello")},
	}},
	{"sequence", "only the first frame has the type definition; later frames are bare values", []udpSpecPacket{
		{"192.168.1.10:40000", []byte("one")},
		{"192.168.1.10:40000", []byte("two")},
		{"10.0.0.2:53", []byte{0x00, 0xff, 0x7f, 0x80}},
		{"[2001:db8::1]:9999", []byte("six")},
		{"[fe80::1%eth0]:1", []byte("zone")},
	}},
	{"empty_payload", "an empty Payload is a zero field and is omitted by gob", []udpSpecPacket{
		{"127.0.0.1:1", []byte{}},
		{"127.0.0.1:1", []byte("x")},
	}},
	{"empty_src", "an empty Src is omitted too", []udpSpecPacket{
		{"", []byte("anon")},
	}},
	{"empty_packet", "both fields zero: an empty struct value", []udpSpecPacket{
		{"", nil},
		{"", nil},
	}},
	{"len_127_128", "payload lengths either side of the 1-byte uint boundary", []udpSpecPacket{
		{"1.2.3.4:5", patterned(127)},
		{"1.2.3.4:5", patterned(128)},
	}},
	{"len_255_256", "payload lengths either side of the 2-byte uint boundary", []udpSpecPacket{
		{"1.2.3.4:5", patterned(255)},
		{"1.2.3.4:5", patterned(256)},
	}},
	{"max_size", "9012 bytes: the default CHISEL_UDP_MAX_SIZE", []udpSpecPacket{
		{"127.0.0.1:65535", patterned(9012)},
	}},
}

// buildUDPStream encodes the packets through udpChannel.encode, exactly as
// the tunnel does, and records the bytes each call appended.
func buildUDPStream(t *testing.T, s udpStreamSpec) udpFrameStream {
	t.Helper()
	var buf bytes.Buffer
	ch := newUDPChannelForTest(&buf)
	out := udpFrameStream{Name: s.name, Note: s.note}
	for _, p := range s.packets {
		before := buf.Len()
		if err := ch.encode(p.src, p.payload); err != nil {
			t.Fatal(err)
		}
		out.Packets = append(out.Packets, udpFramePacket{
			Src:        p.src,
			PayloadHex: hex.EncodeToString(p.payload),
			FrameHex:   hex.EncodeToString(buf.Bytes()[before:]),
		})
	}
	out.StreamHex = hex.EncodeToString(buf.Bytes())
	return out
}

func generateUDPFrames(t *testing.T) []byte {
	t.Helper()
	f := udpFramesFile{
		Schema: udpFramesSchema,
		Note: "Generated from Go (share/tunnel/udp.go) by TestFixtureUDPFramesRegenerates; do not edit by hand. " +
			"Each stream is one gob.Encoder writing udpPacket{Src, Payload} values to an SSH channel.",
	}
	for _, s := range udpStreamSpecs {
		f.Streams = append(f.Streams, buildUDPStream(t, s))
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

func TestFixtureUDPFramesRegenerates(t *testing.T) {
	want := generateUDPFrames(t)
	if os.Getenv("UPDATE_FIXTURES") != "" {
		if err := os.WriteFile(udpFramesPath, want, 0644); err != nil {
			t.Fatal(err)
		}
		return
	}
	got, err := os.ReadFile(udpFramesPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("fixtures/udp.json is stale; regenerate with UPDATE_FIXTURES=1 go test ./share/tunnel -run UDPFrames")
	}
}

// TestFixtureUDPFramesDecode feeds each committed stream back through
// udpChannel.decode and checks the fields, so the fixture is proven readable
// by Go's own decoder and not merely reproducible.
func TestFixtureUDPFramesDecode(t *testing.T) {
	b, err := os.ReadFile(udpFramesPath)
	if err != nil {
		t.Fatal(err)
	}
	var f udpFramesFile
	if err := json.Unmarshal(b, &f); err != nil {
		t.Fatal(err)
	}
	if f.Schema != udpFramesSchema || len(f.Streams) == 0 {
		t.Fatalf("schema %q, %d streams", f.Schema, len(f.Streams))
	}
	for _, s := range f.Streams {
		ch := newUDPChannelForTest(bytes.NewBuffer(mustHex(t, s.StreamHex)))
		for i, p := range s.Packets {
			var got udpPacket
			if err := ch.decode(&got); err != nil {
				t.Fatalf("%s[%d]: %v", s.Name, i, err)
			}
			want := mustHex(t, p.PayloadHex)
			if got.Src != p.Src || !bytes.Equal(got.Payload, want) {
				t.Fatalf("%s[%d]: got %q/%x, want %q/%x", s.Name, i, got.Src, got.Payload, p.Src, want)
			}
		}
	}
}

func mustHex(t *testing.T, s string) []byte {
	t.Helper()
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func newUDPChannelForTest(rw io.ReadWriter) *udpChannel {
	return &udpChannel{r: gob.NewDecoder(rw), w: gob.NewEncoder(rw)}
}
