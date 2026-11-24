package harness

import (
	"bufio"
	"encoding/base64"
	"io"
	"net"
	"net/http"
	"strconv"
	"sync/atomic"
	"testing"
	"time"
)

// Proxy is a test outbound proxy that counts tunnelled connections.
type Proxy struct {
	Addr string
	n    atomic.Int32
}

// Count is the number of connections the proxy has tunnelled.
func (p *Proxy) Count() int { return int(p.n.Load()) }

func startListener(t testing.TB, handle func(net.Conn)) string {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { l.Close() })
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			go handle(c)
		}
	}()
	return l.Addr().String()
}

func pipe(a, b net.Conn) {
	done := make(chan struct{}, 2)
	cp := func(d, s net.Conn) { io.Copy(d, s); done <- struct{}{} }
	go cp(a, b)
	go cp(b, a)
	<-done
	a.Close()
	b.Close()
}

// StartConnectProxy starts an HTTP CONNECT proxy.
func StartConnectProxy(t testing.TB) *Proxy {
	t.Helper()
	return startConnectProxy(t, "")
}

// startConnectProxy requires Basic credentials "user:pass" when creds is non-empty.
func startConnectProxy(t testing.TB, creds string) *Proxy {
	t.Helper()
	p := &Proxy{}
	p.Addr = startListener(t, func(c net.Conn) {
		br := bufio.NewReader(c)
		req, err := http.ReadRequest(br)
		if err != nil || req.Method != http.MethodConnect {
			c.Close()
			return
		}
		if creds != "" && req.Header.Get("Proxy-Authorization") != "Basic "+base64.StdEncoding.EncodeToString([]byte(creds)) {
			c.Write([]byte("HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n\r\n"))
			c.Close()
			return
		}
		up, err := net.DialTimeout("tcp", req.Host, 5*time.Second)
		if err != nil {
			c.Write([]byte("HTTP/1.1 502 Bad Gateway\r\n\r\n"))
			c.Close()
			return
		}
		p.n.Add(1)
		c.Write([]byte("HTTP/1.1 200 Connection established\r\n\r\n"))
		if n := br.Buffered(); n > 0 {
			b, _ := br.Peek(n)
			up.Write(b)
		}
		pipe(c, up)
	})
	return p
}

// StartSocks5Proxy starts a no-auth SOCKS5 proxy supporting CONNECT.
func StartSocks5Proxy(t testing.TB) *Proxy {
	t.Helper()
	return startSocks5Proxy(t, "", "")
}

// startSocks5Proxy requires RFC 1929 username/password auth when user is non-empty.
func startSocks5Proxy(t testing.TB, user, pass string) *Proxy {
	t.Helper()
	p := &Proxy{}
	p.Addr = startListener(t, func(c net.Conn) {
		fail := func() { c.Close() }
		h := make([]byte, 2)
		if _, err := io.ReadFull(c, h); err != nil || h[0] != 5 {
			fail()
			return
		}
		if _, err := io.ReadFull(c, make([]byte, h[1])); err != nil {
			fail()
			return
		}
		if user == "" {
			c.Write([]byte{5, 0})
		} else if !socks5Authenticate(c, user, pass) {
			fail()
			return
		}
		r := make([]byte, 4)
		if _, err := io.ReadFull(c, r); err != nil || r[1] != 1 {
			fail()
			return
		}
		var host string
		switch r[3] {
		case 1:
			b := make([]byte, 4)
			io.ReadFull(c, b)
			host = net.IP(b).String()
		case 3:
			l := make([]byte, 1)
			io.ReadFull(c, l)
			b := make([]byte, l[0])
			io.ReadFull(c, b)
			host = string(b)
		case 4:
			b := make([]byte, 16)
			io.ReadFull(c, b)
			host = net.IP(b).String()
		default:
			fail()
			return
		}
		pb := make([]byte, 2)
		if _, err := io.ReadFull(c, pb); err != nil {
			fail()
			return
		}
		port := int(pb[0])<<8 | int(pb[1])
		up, err := net.DialTimeout("tcp", net.JoinHostPort(host, strconv.Itoa(port)), 5*time.Second)
		if err != nil {
			c.Write([]byte{5, 5, 0, 1, 0, 0, 0, 0, 0, 0})
			c.Close()
			return
		}
		p.n.Add(1)
		c.Write([]byte{5, 0, 0, 1, 0, 0, 0, 0, 0, 0})
		pipe(c, up)
	})
	return p
}

// StartConnectProxyAuth starts an HTTP CONNECT proxy that demands Basic
// credentials (407 otherwise).
func StartConnectProxyAuth(t testing.TB, user, pass string) *Proxy {
	t.Helper()
	return startConnectProxy(t, user+":"+pass)
}

// StartSocks5ProxyAuth starts a SOCKS5 proxy that demands username/password
// authentication (RFC 1929).
func StartSocks5ProxyAuth(t testing.TB, user, pass string) *Proxy {
	t.Helper()
	return startSocks5Proxy(t, user, pass)
}

// socks5Authenticate selects username/password auth and verifies the
// credentials; the method-selection request was already read.
func socks5Authenticate(c net.Conn, user, pass string) bool {
	c.Write([]byte{5, 2})
	h := make([]byte, 2) // version, ulen
	if _, err := io.ReadFull(c, h); err != nil || h[0] != 1 {
		return false
	}
	u := make([]byte, h[1])
	if _, err := io.ReadFull(c, u); err != nil {
		return false
	}
	pl := make([]byte, 1)
	if _, err := io.ReadFull(c, pl); err != nil {
		return false
	}
	p := make([]byte, pl[0])
	if _, err := io.ReadFull(c, p); err != nil {
		return false
	}
	if string(u) != user || string(p) != pass {
		c.Write([]byte{1, 1})
		return false
	}
	c.Write([]byte{1, 0})
	return true
}
