package harness

import (
	"net/http"
	"testing"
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
	t.Fatal("harness.Do not implemented")
	return Response{}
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
