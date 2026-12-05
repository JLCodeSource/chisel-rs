# Test-only client keys

Generated once with `ssh-keygen` for the client identity tests (decision 0006). They are
public and must never be used for anything but tests.

- `ed25519`, `ed25519.pub`: an unencrypted OpenSSH ed25519 key pair, the supported kind.
- `ed25519-encrypted`: the same type with a passphrase, which the client refuses.
- `ecdsa`: an unencrypted ecdsa-sha2-nistp256 key, refused by type.
