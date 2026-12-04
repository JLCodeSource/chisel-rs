// Command kexcost times the server's half of mlkem768x25519-sha256 with Go's
// crypto/mlkem and crypto/ecdh, as x/crypto/ssh's server does per connection
// (bead crs-ypg): parse the client's ML-KEM-768 encapsulation key, encapsulate
// to it, then X25519 (a key pair and the shared secret). It is the Go side of
// crates/core/examples/kex_cost.rs; the "KEX cost" workflow runs both on a
// GitHub-hosted runner. Not a local benchmark.
//
// It prints one key=value line per measure: the best and the median of the
// batch means, in microseconds per handshake.
package main

import (
	"crypto/ecdh"
	"crypto/mlkem"
	"crypto/rand"
	"fmt"
	"log"
	"sort"
	"time"
)

const (
	batches  = 15
	perBatch = 200
)

// timeIt returns microseconds per call of f: the best and the median batch mean.
func timeIt(f func()) (best, median float64) {
	for range perBatch {
		f() // warm up
	}
	means := make([]float64, batches)
	for i := range means {
		start := time.Now()
		for range perBatch {
			f()
		}
		means[i] = float64(time.Since(start).Nanoseconds()) / 1e3 / perBatch
	}
	sort.Float64s(means)
	return means[0], means[batches/2]
}

func report(name string, best, median float64) {
	fmt.Printf("go %s_us best=%.1f median=%.1f\n", name, best, median)
}

func main() {
	dk, err := mlkem.GenerateKey768()
	if err != nil {
		log.Fatal(err)
	}
	ekBytes := dk.EncapsulationKey().Bytes()
	client, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		log.Fatal(err)
	}
	clientPub := client.PublicKey()

	mb, mm := timeIt(func() {
		ek, err := mlkem.NewEncapsulationKey768(ekBytes)
		if err != nil {
			log.Fatal(err)
		}
		ek.Encapsulate()
	})
	xb, xm := timeIt(func() {
		k, err := ecdh.X25519().GenerateKey(rand.Reader)
		if err != nil {
			log.Fatal(err)
		}
		_ = k.PublicKey().Bytes()
		if _, err := k.ECDH(clientPub); err != nil {
			log.Fatal(err)
		}
	})
	report("mlkem768_encapsulate", mb, mm)
	report("x25519", xb, xm)
	report("server_kex", mb+xb, mm+xm)
}
