package settings

// Fixture conformance: asserts that the Go implementation matches the
// language-neutral golden data in /fixtures (see fixtures/README.md). The
// Rust port is driven from the same files.

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"testing"

	"github.com/jpillora/chisel/share/cio"
)

func loadFixture(t *testing.T, name string, v interface{}) {
	t.Helper()
	b, err := os.ReadFile(filepath.Join("..", "..", "..", "..", "fixtures", name))
	if err != nil {
		t.Fatal(err)
	}
	dec := json.NewDecoder(bytes.NewReader(b))
	dec.DisallowUnknownFields()
	if err := dec.Decode(v); err != nil {
		t.Fatalf("%s: %s", name, err)
	}
}

type remoteFixture struct {
	LocalHost   string `json:"local_host"`
	LocalPort   string `json:"local_port"`
	LocalProto  string `json:"local_proto"`
	RemoteHost  string `json:"remote_host"`
	RemotePort  string `json:"remote_port"`
	RemoteProto string `json:"remote_proto"`
	Socks       bool   `json:"socks"`
	UDPSocks    bool   `json:"udpsocks"`
	Reverse     bool   `json:"reverse"`
	Stdio       bool   `json:"stdio"`
}

type remoteDerived struct {
	Encode   string `json:"encode"`
	String   string `json:"string"`
	Local    string `json:"local"`
	Remote   string `json:"remote"`
	UserAddr string `json:"user_addr"`
}

type remoteCase struct {
	Name    string         `json:"name"`
	Input   string         `json:"input"`
	Parsed  *remoteFixture `json:"parsed"`
	Derived *remoteDerived `json:"derived"`
	Error   string         `json:"error"`
	Note    string         `json:"note"`
}

type remotesFile struct {
	Schema  string       `json:"schema"`
	Remotes []remoteCase `json:"remotes"`
	L4Proto []struct {
		Input string `json:"input"`
		Head  string `json:"head"`
		Proto string `json:"proto"`
	} `json:"l4proto"`
}

func TestFixtureRemotes(t *testing.T) {
	var f remotesFile
	loadFixture(t, "remotes.json", &f)
	if f.Schema != "chisel-rs/remotes/v1" {
		t.Fatalf("schema %q", f.Schema)
	}
	if len(f.Remotes) < 60 || len(f.L4Proto) < 5 {
		t.Fatalf("fixture too small: %d remotes, %d l4proto", len(f.Remotes), len(f.L4Proto))
	}
	seen := map[string]bool{}
	for _, c := range f.Remotes {
		if seen[c.Name] {
			t.Fatalf("duplicate case name %q", c.Name)
		}
		seen[c.Name] = true
		t.Run(c.Name, func(t *testing.T) {
			r, err := DecodeRemote(c.Input)
			if c.Error != "" {
				if c.Parsed != nil || c.Derived != nil {
					t.Fatal("error case must not carry parsed/derived")
				}
				if err == nil {
					t.Fatalf("expected error %q, got %#v", c.Error, r)
				}
				if err.Error() != c.Error {
					t.Fatalf("error %q, want %q", err, c.Error)
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %s", err)
			}
			if c.Parsed == nil || c.Derived == nil {
				t.Fatal("ok case needs parsed and derived")
			}
			got := remoteFixture{
				r.LocalHost, r.LocalPort, r.LocalProto,
				r.RemoteHost, r.RemotePort, r.RemoteProto,
				r.Socks, r.UDPSocks, r.Reverse, r.Stdio,
			}
			if !reflect.DeepEqual(got, *c.Parsed) {
				t.Fatalf("parsed\n  %+v\nwant\n  %+v", got, *c.Parsed)
			}
			d := remoteDerived{r.Encode(), r.String(), r.Local(), r.Remote(), r.UserAddr()}
			if d != *c.Derived {
				t.Fatalf("derived\n  %+v\nwant\n  %+v", d, *c.Derived)
			}
		})
	}
	for _, c := range f.L4Proto {
		head, proto := L4Proto(c.Input)
		if head != c.Head || proto != c.Proto {
			t.Errorf("L4Proto(%q) = %q, %q; want %q, %q", c.Input, head, proto, c.Head, c.Proto)
		}
	}
}

type fixtureUser struct {
	Name  string   `json:"name"`
	Pass  string   `json:"pass"`
	Addrs []string `json:"addrs"`
}

type accessCheck struct {
	User    string `json:"user"`
	Addr    string `json:"addr"`
	Allowed bool   `json:"allowed"`
}

type authfileCase struct {
	Name string `json:"name"`
	// File is the authfile content, verbatim
	File        string        `json:"file"`
	Users       []fixtureUser `json:"users"`
	Access      []accessCheck `json:"access"`
	Error       string        `json:"error"`
	ErrorPrefix string        `json:"error_prefix"`
}

type usersFile struct {
	Schema    string `json:"schema"`
	ParseAuth []struct {
		Input string `json:"input"`
		User  string `json:"user"`
		Pass  string `json:"pass"`
	} `json:"parse_auth"`
	Authfiles []authfileCase `json:"authfiles"`
}

// loadAuthfile loads the case's file through the real authfile loader.
func loadAuthfile(t *testing.T, c authfileCase) (*UserIndex, error) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "users.json")
	if err := os.WriteFile(path, []byte(c.File), 0600); err != nil {
		t.Fatal(err)
	}
	index := NewUserIndex(cio.NewLogger("test"))
	index.configFile = path
	return index, index.loadUserIndex()
}

// checkAuthfileError reports whether the case expects an error, asserting it.
func checkAuthfileError(t *testing.T, c authfileCase, err error) bool {
	t.Helper()
	if c.Error == "" && c.ErrorPrefix == "" {
		if err != nil {
			t.Fatalf("unexpected error: %s", err)
		}
		return false
	}
	if err == nil {
		t.Fatalf("expected error %q%q", c.Error, c.ErrorPrefix)
	}
	if c.Error != "" && err.Error() != c.Error {
		t.Fatalf("error %q, want %q", err, c.Error)
	}
	if c.ErrorPrefix != "" && !strings.HasPrefix(err.Error(), c.ErrorPrefix) {
		t.Fatalf("error %q, want prefix %q", err, c.ErrorPrefix)
	}
	return true
}

func TestFixtureUsers(t *testing.T) {
	var f usersFile
	loadFixture(t, "users.json", &f)
	if f.Schema != "chisel-rs/users/v1" {
		t.Fatalf("schema %q", f.Schema)
	}
	if len(f.ParseAuth) < 8 || len(f.Authfiles) < 15 {
		t.Fatalf("fixture too small: %d parse_auth, %d authfiles", len(f.ParseAuth), len(f.Authfiles))
	}
	for _, c := range f.ParseAuth {
		u, p := ParseAuth(c.Input)
		if u != c.User || p != c.Pass {
			t.Errorf("ParseAuth(%q) = %q, %q; want %q, %q", c.Input, u, p, c.User, c.Pass)
		}
	}
	for _, c := range f.Authfiles {
		t.Run(c.Name, func(t *testing.T) {
			index, err := loadAuthfile(t, c)
			if checkAuthfileError(t, c, err) {
				return
			}
			var names []string
			index.RLock()
			for n := range index.inner {
				names = append(names, n)
			}
			index.RUnlock()
			sort.Strings(names)
			var want []string
			for _, u := range c.Users {
				want = append(want, u.Name)
			}
			if !reflect.DeepEqual(names, want) {
				t.Fatalf("users %v, want %v (fixture users must be sorted by name)", names, want)
			}
			for _, w := range c.Users {
				u, _ := index.Get(w.Name)
				addrs := []string{}
				for _, a := range u.Addrs {
					addrs = append(addrs, a.String())
				}
				if u.Pass != w.Pass || !reflect.DeepEqual(addrs, w.Addrs) {
					t.Errorf("user %q = pass %q addrs %q, want pass %q addrs %q", w.Name, u.Pass, addrs, w.Pass, w.Addrs)
				}
			}
			for _, a := range c.Access {
				u, ok := index.Get(a.User)
				if !ok {
					t.Fatalf("access check for unknown user %q", a.User)
				}
				if got := u.HasAccess(a.Addr); got != a.Allowed {
					t.Errorf("%q HasAccess(%q) = %v, want %v", a.User, a.Addr, got, a.Allowed)
				}
			}
		})
	}
}
