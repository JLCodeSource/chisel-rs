package harness

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

// WriteAuthFile writes a --authfile granting user:pass the given address
// regexes (an empty list grants nothing) and returns its path.
func WriteAuthFile(t testing.TB, user, pass string, addrs ...string) string {
	t.Helper()
	if addrs == nil {
		addrs = []string{}
	}
	b, err := json.Marshal(map[string][]string{user + ":" + pass: addrs})
	if err != nil {
		t.Fatal(err)
	}
	f := filepath.Join(t.TempDir(), "users.json")
	if err := os.WriteFile(f, b, 0o600); err != nil {
		t.Fatal(err)
	}
	return f
}
