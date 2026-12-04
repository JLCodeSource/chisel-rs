//! What the server's half of `mlkem768x25519-sha256` costs per connection (bead crs-ypg).
//!
//! The same crate calls, with the same versions, as russh's `MlKem768X25519Kex::server_dh`
//! (`vendor/russh/src/kex/hybrid_mlkem.rs`), which is crate-private: parse the client's
//! ML-KEM-768 encapsulation key, encapsulate to it, then X25519 (a key pair and the shared
//! point). `conformance/cmd/kexcost` does the same with Go's `crypto/mlkem` and `crypto/ecdh`;
//! the `KEX cost` workflow runs both on a GitHub-hosted runner. Not a local benchmark.
//!
//! Prints one `key=value` line per measure: the best and the median of the batch means,
//! in microseconds per handshake.

use std::hint::black_box;
use std::time::Instant;

use curve25519_dalek::montgomery::MontgomeryPoint;
use ml_kem::kem::{Encapsulate, EncapsulationKey};
use ml_kem::{Kem, KeyExport, MlKem768, TryKeyInit};

const BATCHES: usize = 15;
const PER_BATCH: u32 = 200;

/// Microseconds per call of `f`: (best, median) over the batch means.
fn time(mut f: impl FnMut()) -> (f64, f64) {
    for _ in 0..PER_BATCH {
        f(); // warm up
    }
    let mut means: Vec<f64> = (0..BATCHES)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..PER_BATCH {
                f();
            }
            start.elapsed().as_secs_f64() * 1e6 / f64::from(PER_BATCH)
        })
        .collect();
    means.sort_by(f64::total_cmp);
    (means[0], means[BATCHES / 2])
}

fn report(name: &str, (best, median): (f64, f64)) {
    println!("rust {name}_us best={best:.1} median={median:.1}");
}

fn main() {
    // What a client sends: a fresh ML-KEM-768 encapsulation key and an X25519 public key.
    let (_dk, ek) = MlKem768::generate_keypair_from_rng(&mut rand::rng());
    let ek_bytes = ek.to_bytes();
    let client_x25519 = MontgomeryPoint::mul_base_clamped(rand::random::<[u8; 32]>());

    let mlkem = time(|| {
        let ek = EncapsulationKey::<MlKem768>::new_from_slice(&ek_bytes).unwrap();
        black_box(ek.encapsulate_with_rng(&mut rand::rng()));
    });
    let x25519 = time(|| {
        let secret = rand::random::<[u8; 32]>();
        black_box(MontgomeryPoint::mul_base_clamped(secret));
        black_box(client_x25519.mul_clamped(secret));
    });
    report("mlkem768_encapsulate", mlkem);
    report("x25519", x25519);
    report("server_kex", (mlkem.0 + x25519.0, mlkem.1 + x25519.1));
}
