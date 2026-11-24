package harness

import (
	"io"
	"net/http"
	"testing"
	"time"
)

// Response is an HTTP response read in full.
type Response struct {
	Status int
	Header http.Header
	Body   string
}

// Do sends req (10 s timeout, no redirects followed) and reads the whole response.
func Do(t testing.TB, req *http.Request) Response {
	t.Helper()
	cl := &http.Client{
		Timeout:       10 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
	resp, err := cl.Do(req)
	if err != nil {
		t.Fatalf("%s %s: %v", req.Method, req.URL, err)
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatalf("read response body: %v", err)
	}
	return Response{Status: resp.StatusCode, Header: resp.Header, Body: string(b)}
}

// Get is Do for a plain GET of url.
func Get(t testing.TB, url string) Response {
	t.Helper()
	req, err := http.NewRequest(http.MethodGet, url, nil)
	if err != nil {
		t.Fatal(err)
	}
	return Do(t, req)
}
