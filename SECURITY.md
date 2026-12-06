# Security policy

## Supported versions

Only the latest minor release of chisel-rs gets security fixes.

| Version | Supported |
| ------- | --------- |
| 0.2.x   | yes (moves to 0.3.x when 0.3.0 is released) |
| older   | no |

A fix ships as a patch release of the supported minor (for example 0.2.1).

## Reporting a vulnerability

**Do not open a public issue, pull request or discussion for a vulnerability.**

Use GitHub's private vulnerability reporting: open the repository's
[Security tab](https://github.com/JLCodeSource/chisel-rs/security) and choose
**Report a vulnerability**, or go straight to
<https://github.com/JLCodeSource/chisel-rs/security/advisories/new>. The report is visible only to
the maintainer.

Please include:

- the version (`chisel --version`) and how you installed it, plus the platform;
- the command lines or API calls involved on each side, and whether `--extended` was on;
- what you expected and what happened, with a proof of concept if you have one (a script, a
  packet capture or a small test);
- the impact as you see it: what an attacker needs, and what they get;
- whether the issue also affects the Go original, if you tried it.

## What to expect

chisel-rs has one maintainer, so these are intentions, not guarantees:

- an acknowledgement within about 7 days;
- an assessment, and a fix plan or a reason it is not a vulnerability, within about 30 days;
- a fix in a patch release, with a published GitHub security advisory that credits you unless you
  prefer not to be named. Where it applies we also file a RustSec advisory, and the advisory
  carries a CVE.

Please keep the details private until the fix is released. If you have not heard back in the
time above, say so on the report.

## Scope

In scope: this repository's Rust code (the `chisel-rs` crates and the patched `chisel-rs-russh`
fork), its release archives and its extensions (`--extended`: client keys, mappings, VPN mode).

Out of scope here:

- the Go original under `upstream/chisel/`, which is jpillora's code: report issues in it to
  [jpillora/chisel](https://github.com/jpillora/chisel). If a bug is in both, report it to both,
  and mention it in the report here;
- vulnerabilities in dependencies with no effect on chisel-rs (report them to the dependency;
  do tell us if chisel-rs is reachable through them);
- a server that is run without `--auth` or an identities file, or a tunnel that is used to reach
  what its operator allowed, which is how chisel works.

How a release is made after a report is in [docs/publishing.md](docs/publishing.md#security-advisories-and-patch-releases).
