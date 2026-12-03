package conformance_test

import (
	"crypto/sha256"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"sync"
	"testing"

	"github.com/jpillora/chisel/conformance/harness"
)

// Large transfers over a keep-alive tunnelled connection. Go caps every incoming
// WebSocket message at 512 KiB (share/cnet/conn_ws.go:21,25), so a peer that writes
// oversized messages gets its websocket killed mid-transfer (pf-zwi).

const bulkSize = 10 << 20

func bulkBody(n int) []byte {
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(i*31 + i>>8)
	}
	return b
}

func startBulkBackend(t *testing.T) (port string, sum [32]byte) {
	t.Helper()
	body := bulkBody(bulkSize)
	sum = sha256.Sum256(body)
	ts := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Length", fmt.Sprint(len(body)))
		w.Write(body)
	}))
	t.Cleanup(ts.Close)
	u, _ := url.Parse(ts.URL)
	return u.Port(), sum
}

func fetchIntact(client *http.Client, addr string, want [32]byte) error {
	resp, err := client.Get("http://" + addr + "/")
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	h := sha256.New()
	n, err := io.Copy(h, resp.Body)
	if err != nil {
		return fmt.Errorf("after %d bytes: %w", n, err)
	}
	var got [32]byte
	copy(got[:], h.Sum(nil))
	if n != bulkSize || got != want {
		return fmt.Errorf("corrupt download: %d bytes", n)
	}
	return nil
}

// Several 10 MB downloads over one keep-alive tunnelled connection, then
// concurrent ones, all complete intact.
//
// conformance:tags viable
func TestLargeTransfersKeepAlive(t *testing.T) {
	backend, sum := startBulkBackend(t)
	local := harness.FreePort(t)
	srv := harness.StartServer(t)
	harness.StartClient(t, srv, fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%s", local, backend))
	addr := fmt.Sprintf("127.0.0.1:%d", local)
	harness.WaitPort(t, addr, harness.PortWait)

	client := &http.Client{Transport: &http.Transport{MaxIdleConnsPerHost: 8}}
	defer client.CloseIdleConnections()
	for i := 0; i < 4; i++ {
		if err := fetchIntact(client, addr, sum); err != nil {
			t.Fatalf("sequential download %d: %v", i, err)
		}
	}
	var wg sync.WaitGroup
	errs := make(chan error, 4)
	for i := 0; i < 4; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := fetchIntact(client, addr, sum); err != nil {
				errs <- err
			}
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatalf("concurrent download: %v", err)
	}
}
