package main

// The TUN checks of the VPN's packet channel (crs-33o6): `with-tun` opens a TUN device and
// runs a command with it open as descriptor 3 (what `chisel client --vpn-tun-fd 3` takes), and
// `ping` sends ICMP echo requests. Linux only, which is all the containers are.

import (
	"errors"
	"flag"
	"fmt"
	"net"
	"os"
	"os/exec"
	"syscall"
	"time"
	"unsafe"
)

const (
	tunSetIff = 0x400454ca // TUNSETIFF
	iffTun    = 0x0001
	iffNoPI   = 0x1000
)

// with-tun NAME -- COMMAND ARGS...: creates the TUN device NAME (no packet information) and
// replaces itself with the command, the device open as descriptor 3. It is the command's own
// process from then on (so a signal reaches it, and the test's pid file names it), and the
// device lives while the command holds the descriptor: it needs `ip link set NAME up` and an
// address from outside.
func withTun(args []string) error {
	if len(args) < 3 || args[1] != "--" {
		return errors.New("usage: probe with-tun NAME -- COMMAND ARGS...")
	}
	path, err := exec.LookPath(args[2])
	if err != nil {
		return err
	}
	fd, err := syscall.Open("/dev/net/tun", syscall.O_RDWR|syscall.O_CLOEXEC, 0)
	if err != nil {
		return err
	}
	var req [40]byte // struct ifreq: the name, then the flags
	copy(req[:16], args[0])
	*(*uint16)(unsafe.Pointer(&req[16])) = iffTun | iffNoPI
	if _, _, e := syscall.Syscall(syscall.SYS_IOCTL, uintptr(fd), tunSetIff, uintptr(unsafe.Pointer(&req[0]))); e != 0 {
		return fmt.Errorf("TUNSETIFF %s: %w", args[0], e)
	}
	// Dup3 over 3 leaves the copy without close-on-exec, whatever the Go runtime had there.
	if fd == 3 {
		if fd, err = syscall.Dup(3); err != nil {
			return err
		}
	}
	if err := syscall.Dup3(fd, 3, 0); err != nil {
		return err
	}
	return syscall.Exec(path, args[2:], os.Environ())
}

// ping [-n N] [-every D] ADDR: sends N ICMP echo requests, one every D, and succeeds when any
// is answered by ADDR. Raw ICMP sockets need CAP_NET_RAW, which containers have by default.
func pingCmd(args []string) error {
	fs := flag.NewFlagSet("ping", flag.ExitOnError)
	n := fs.Int("n", 3, "echo requests to send")
	every := fs.Duration("every", time.Second, "the time between them")
	fs.Parse(args)
	if fs.NArg() != 1 {
		return errors.New("usage: probe ping [-n N] [-every D] ADDR")
	}
	dst, err := net.ResolveIPAddr("ip4", fs.Arg(0))
	if err != nil {
		return err
	}
	conn, err := net.DialIP("ip4:icmp", nil, dst)
	if err != nil {
		return err
	}
	defer conn.Close()
	id := os.Getpid() & 0xffff
	for seq := 1; seq <= *n; seq++ {
		if _, err := conn.Write(echoRequest(id, seq)); err != nil {
			return err
		}
		conn.SetReadDeadline(time.Now().Add(*every))
		for {
			buf := make([]byte, 1500)
			got, err := conn.Read(buf)
			if err != nil {
				break // no answer in time: the next request
			}
			// A raw socket hands over the IP header; the ICMP message follows it.
			if got < 20 || got < int(buf[0]&0xf)*4+8 {
				continue
			}
			icmp := buf[int(buf[0]&0xf)*4 : got]
			if icmp[0] == 0 && int(icmp[4])<<8|int(icmp[5]) == id && int(icmp[6])<<8|int(icmp[7]) == seq {
				fmt.Println("ok")
				return nil
			}
		}
	}
	return fmt.Errorf("no answer from %s to %d echo requests", dst, *n)
}

// echoRequest is an ICMP echo request: type 8, the identifier and sequence, and 32 bytes.
func echoRequest(id, seq int) []byte {
	m := make([]byte, 8+32)
	m[0] = 8
	m[4], m[5], m[6], m[7] = byte(id>>8), byte(id), byte(seq>>8), byte(seq)
	for i := 8; i < len(m); i++ {
		m[i] = byte(i)
	}
	var sum uint32
	for i := 0; i < len(m); i += 2 {
		sum += uint32(m[i])<<8 | uint32(m[i+1])
	}
	for sum>>16 != 0 {
		sum = sum&0xffff + sum>>16
	}
	m[2], m[3] = ^byte(sum>>8), ^byte(sum)
	return m
}
