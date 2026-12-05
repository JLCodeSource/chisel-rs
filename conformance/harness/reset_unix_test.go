//go:build unix

package harness

import (
	"errors"
	"net"
	"os"
	"syscall"
	"testing"
	"time"
)

// A proxy that is down accepts each connection and resets it at once, so on a
// loaded machine the RST can land before the dialler has checked that its
// connect completed, and the dial itself fails with "connection reset by peer"
// (crs-5g1q). That is still a cut connection on a listening port, unlike a
// refused one. dialAfterReset makes that ordering certain.
func TestResetProxyDownCutsADialThatSeesTheReset(t *testing.T) {
	p := StartResetProxy(t, StartEcho(t))
	p.Down()
	c, err := dialAfterReset(t, p.Port)
	assertDialCut(t, "dial that saw the reset", c, err)
}

// errConnReset is the error a connection reset by its peer fails with.
var errConnReset = syscall.ECONNRESET

// dialAfterReset connects to 127.0.0.1:port the way net.Dial does (a
// non-blocking connect, then a check of SO_ERROR), but makes the check only once
// the connection has an error pending or two seconds have passed. It returns the
// error net.Dial would return for that pending error.
func dialAfterReset(t *testing.T, port int) (net.Conn, error) {
	t.Helper()
	fd, err := syscall.Socket(syscall.AF_INET, syscall.SOCK_STREAM, 0)
	if err != nil {
		t.Fatal(err)
	}
	if err := syscall.SetNonblock(fd, true); err != nil {
		syscall.Close(fd)
		t.Fatal(err)
	}
	err = syscall.Connect(fd, &syscall.SockaddrInet4{Port: port, Addr: [4]byte{127, 0, 0, 1}})
	if err != nil && !errors.Is(err, syscall.EINPROGRESS) {
		syscall.Close(fd)
		return nil, dialErr(port, err)
	}
	var pending int
	for deadline := time.Now().Add(2 * time.Second); time.Now().Before(deadline); time.Sleep(10 * time.Millisecond) {
		if pending, err = syscall.GetsockoptInt(fd, syscall.SOL_SOCKET, syscall.SO_ERROR); err != nil || pending != 0 {
			break
		}
	}
	if err == nil && pending != 0 {
		err = syscall.Errno(pending)
	}
	if err != nil {
		syscall.Close(fd)
		return nil, dialErr(port, err)
	}
	f := os.NewFile(uintptr(fd), "dialAfterReset")
	defer f.Close()
	return net.FileConn(f)
}

func dialErr(port int, err error) error {
	return &net.OpError{Op: "dial", Net: "tcp", Addr: &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: port}, Err: os.NewSyscallError("connect", err)}
}
