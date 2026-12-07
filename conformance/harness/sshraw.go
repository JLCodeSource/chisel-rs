package harness

import (
	"bufio"
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/ecdh"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"strings"
	"testing"
	"time"
)

// SSHAuthFailures runs a raw SSH userauth exchange against the chisel server on port and
// returns the method list of each SSH_MSG_USERAUTH_FAILURE it sends: the answer to a "none"
// request, then to a "password" request for each of passwords, all as user. x/crypto's client
// never retries a method and cannot show the list, so the peer speaks the transport and the
// userauth protocol itself (RFC 4253, RFC 4252): curve25519-sha256 key exchange, aes128-ctr and
// hmac-sha2-256, over the chisel websocket. The host key is not checked: it is a peer for
// looking at a server, not for trusting one.
func SSHAuthFailures(t testing.TB, port int, user string, passwords ...string) [][]string {
	t.Helper()
	ws, err := DialChiselWS(port)
	if err != nil {
		t.Fatalf("websocket dial: %v", err)
	}
	defer ws.Close()
	p := &rawSSH{conn: &wsConn{ws: ws}}
	p.r = bufio.NewReader(p.conn)
	ws.UnderlyingConn().SetDeadline(time.Now().Add(10 * time.Second))
	if err := p.handshake(); err != nil {
		t.Fatalf("raw ssh handshake: %v", err)
	}
	lists := [][]string{p.userauth(t, user, "none")}
	for _, pw := range passwords {
		lists = append(lists, p.userauth(t, user, "password", []byte{0}, appendString(nil, []byte(pw))))
	}
	return lists
}

// userauth sends one SSH_MSG_USERAUTH_REQUEST for method (with its extra fields) and returns the
// method list of the failure the server answers with; any other answer fails the test.
func (p *rawSSH) userauth(t testing.TB, user, method string, extra ...[]byte) []string {
	t.Helper()
	msg := []byte{msgUserauthRequest}
	msg = appendString(msg, []byte(user))
	msg = appendString(msg, []byte("ssh-connection"))
	msg = appendString(msg, []byte(method))
	for _, e := range extra {
		msg = append(msg, e...)
	}
	if err := p.write(msg); err != nil {
		t.Fatalf("raw ssh: %v", err)
	}
	reply, err := p.read()
	if err != nil {
		t.Fatalf("raw ssh: reading the reply to %q: %v", method, err)
	}
	if reply[0] != msgUserauthFailure {
		t.Fatalf("raw ssh: the reply to %q is message %d, not a failure", method, reply[0])
	}
	names, _, err := readString(reply[1:])
	if err != nil {
		t.Fatalf("raw ssh: %v", err)
	}
	return strings.Split(string(names), ",")
}

const (
	msgDisconnect      = 1
	msgServiceRequest  = 5
	msgServiceAccept   = 6
	msgKexInit         = 20
	msgNewKeys         = 21
	msgKexECDHInit     = 30
	msgKexECDHReply    = 31
	msgUserauthRequest = 50
	msgUserauthFailure = 51
)

// rawSSH is one side of an SSH transport (RFC 4253): packets, then, after the key exchange,
// encrypted and authenticated ones.
type rawSSH struct {
	conn          net.Conn
	r             *bufio.Reader
	seqIn, seqOut uint32
	secure        bool
	enc, dec      cipher.Stream
	macOut, macIn []byte
}

func appendString(b, s []byte) []byte {
	return append(binary.BigEndian.AppendUint32(b, uint32(len(s))), s...)
}

func readString(b []byte) (s, rest []byte, err error) {
	if len(b) < 4 {
		return nil, nil, io.ErrUnexpectedEOF
	}
	n := binary.BigEndian.Uint32(b)
	if uint64(len(b)-4) < uint64(n) {
		return nil, nil, io.ErrUnexpectedEOF
	}
	return b[4 : 4+n], b[4+n:], nil
}

// mpint is k as an SSH mpint: big-endian, no leading zeros, a zero byte first if the top bit is set.
func mpint(k []byte) []byte {
	k = bytes.TrimLeft(k, "\x00")
	if len(k) > 0 && k[0]&0x80 != 0 {
		k = append([]byte{0}, k...)
	}
	return appendString(nil, k)
}

func (p *rawSSH) write(payload []byte) error {
	block := 8
	if p.secure {
		block = 16
	}
	pad := block - (5+len(payload))%block
	if pad < 4 {
		pad += block
	}
	packet := binary.BigEndian.AppendUint32(nil, uint32(1+len(payload)+pad))
	packet = append(packet, byte(pad))
	packet = append(packet, payload...)
	padding := make([]byte, pad)
	rand.Read(padding)
	packet = append(packet, padding...)
	var mac []byte
	if p.secure {
		h := hmac.New(sha256.New, p.macOut)
		h.Write(binary.BigEndian.AppendUint32(nil, p.seqOut))
		h.Write(packet)
		mac = h.Sum(nil)
		p.enc.XORKeyStream(packet, packet)
	}
	p.seqOut++
	_, err := p.conn.Write(append(packet, mac...))
	return err
}

func (p *rawSSH) read() ([]byte, error) {
	for {
		payload, err := p.readPacket()
		if err != nil {
			return nil, err
		}
		switch payload[0] {
		case msgDisconnect:
			text, _, _ := readString(payload[5:])
			return nil, fmt.Errorf("the server disconnected: %q", text)
		case 2, 3, 4: // ignore, unimplemented, debug
			continue
		}
		return payload, nil
	}
}

func (p *rawSSH) readPacket() ([]byte, error) {
	first := make([]byte, 4)
	if p.secure {
		first = make([]byte, 16)
	}
	if _, err := io.ReadFull(p.r, first); err != nil {
		return nil, err
	}
	if p.secure {
		p.dec.XORKeyStream(first, first)
	}
	length := binary.BigEndian.Uint32(first)
	if length < 2 || length > 1<<16 {
		return nil, fmt.Errorf("bad packet length %d", length)
	}
	rest := make([]byte, int(length)+4-len(first))
	if _, err := io.ReadFull(p.r, rest); err != nil {
		return nil, err
	}
	if p.secure {
		p.dec.XORKeyStream(rest, rest)
	}
	packet := append(first, rest...)
	if p.secure {
		mac := make([]byte, sha256.Size)
		if _, err := io.ReadFull(p.r, mac); err != nil {
			return nil, err
		}
		h := hmac.New(sha256.New, p.macIn)
		h.Write(binary.BigEndian.AppendUint32(nil, p.seqIn))
		h.Write(packet)
		if !hmac.Equal(mac, h.Sum(nil)) {
			return nil, fmt.Errorf("bad MAC on packet %d", p.seqIn)
		}
	}
	p.seqIn++
	pad := int(packet[4])
	if pad+1 > int(length) {
		return nil, fmt.Errorf("bad padding length %d", pad)
	}
	return packet[5 : 4+length-uint32(pad)], nil
}

func (p *rawSSH) handshake() error {
	const (
		clientVersion = "SSH-chisel-v3-client" // protocol.md §2: the chisel client's own
	)
	if _, err := io.WriteString(p.conn, clientVersion+"\r\n"); err != nil {
		return err
	}
	var serverVersion string
	for {
		line, err := p.r.ReadString('\n')
		if err != nil {
			return fmt.Errorf("reading the server's version: %w", err)
		}
		if strings.HasPrefix(line, "SSH-") {
			serverVersion = strings.TrimRight(line, "\r\n")
			break
		}
	}

	// KEXINIT.
	kexinit := []byte{msgKexInit}
	cookie := make([]byte, 16)
	rand.Read(cookie)
	kexinit = append(kexinit, cookie...)
	for _, list := range []string{
		"curve25519-sha256",                                          // key exchange
		"ecdsa-sha2-nistp256,ssh-ed25519,rsa-sha2-256",               // host key
		"aes128-ctr", "aes128-ctr", "hmac-sha2-256", "hmac-sha2-256", // ciphers, MACs
		"none", "none", "", "", // compression, languages
	} {
		kexinit = appendString(kexinit, []byte(list))
	}
	kexinit = append(kexinit, 0, 0, 0, 0, 0) // no guessed packet, reserved
	if err := p.write(kexinit); err != nil {
		return err
	}
	theirInit, err := p.read()
	if err != nil {
		return fmt.Errorf("reading the server's KEXINIT: %w", err)
	}
	if theirInit[0] != msgKexInit {
		return fmt.Errorf("expected KEXINIT, got message %d", theirInit[0])
	}

	// Curve25519 exchange.
	priv, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return err
	}
	if err := p.write(appendString([]byte{msgKexECDHInit}, priv.PublicKey().Bytes())); err != nil {
		return err
	}
	reply, err := p.read()
	if err != nil {
		return fmt.Errorf("reading the key exchange reply: %w", err)
	}
	if reply[0] != msgKexECDHReply {
		return fmt.Errorf("expected KEX_ECDH_REPLY, got message %d", reply[0])
	}
	hostKey, rest, err := readString(reply[1:])
	if err != nil {
		return err
	}
	theirPub, _, err := readString(rest)
	if err != nil {
		return err
	}
	pub, err := ecdh.X25519().NewPublicKey(theirPub)
	if err != nil {
		return err
	}
	secret, err := priv.ECDH(pub)
	if err != nil {
		return err
	}
	k := mpint(secret)

	h := sha256.New()
	for _, s := range [][]byte{[]byte(clientVersion), []byte(serverVersion), kexinit, theirInit, hostKey, priv.PublicKey().Bytes(), theirPub} {
		h.Write(appendString(nil, s))
	}
	h.Write(k)
	exchange := h.Sum(nil)

	// The session id is the first exchange hash; each key is a hash of K, H, a letter and it.
	derive := func(letter byte) []byte {
		d := sha256.New()
		d.Write(k)
		d.Write(exchange)
		d.Write([]byte{letter})
		d.Write(exchange)
		return d.Sum(nil)
	}
	if err := p.write([]byte{msgNewKeys}); err != nil {
		return err
	}
	if m, err := p.read(); err != nil || m[0] != msgNewKeys {
		return fmt.Errorf("expected NEWKEYS, got %v: %v", m, err)
	}
	encKey, decKey := derive('C')[:16], derive('D')[:16]
	encBlock, err := aes.NewCipher(encKey)
	if err != nil {
		return err
	}
	decBlock, err := aes.NewCipher(decKey)
	if err != nil {
		return err
	}
	p.enc = cipher.NewCTR(encBlock, derive('A')[:16])
	p.dec = cipher.NewCTR(decBlock, derive('B')[:16])
	p.macOut, p.macIn = derive('E'), derive('F')
	p.secure = true

	if err := p.write(appendString([]byte{msgServiceRequest}, []byte("ssh-userauth"))); err != nil {
		return err
	}
	if m, err := p.read(); err != nil || m[0] != msgServiceAccept {
		return fmt.Errorf("expected SERVICE_ACCEPT, got %v: %v", m, err)
	}
	return nil
}
