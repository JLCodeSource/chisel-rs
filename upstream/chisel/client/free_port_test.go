package chclient

import (
	"net"
	"strconv"
	"testing"
)

// freeTestPort returns a port that is free to listen on, on all interfaces as
// a client remote given only a port binds, so a test never depends on a fixed
// port being free (pf-81n).
func freeTestPort(t *testing.T) string {
	t.Helper()
	l, err := net.Listen("tcp", ":0")
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	return strconv.Itoa(l.Addr().(*net.TCPAddr).Port)
}
