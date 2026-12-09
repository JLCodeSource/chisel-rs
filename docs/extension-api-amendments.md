# Extension API (0016): amendments the implementation steps took

Amends [0016](decisions/0016-extension-api.md) (the file lands with PR for crs-3kjg; fold these into it when both are on
`dev`). Each entry names the step that took it, and is easy to change: it is the maintainer's principle of a
sensible default with an easy override.

## A1. An enabled extension with wire names needs `extension_domain` (crs-6thm, step 3)

**Question** (from step 2): an extension whose `Capability` declares wire names, enabled on a server with an
empty `extension_domain`. A start error, or simply never agreed?

**Decision: a start error.** `Server::new` fails with `extension "<name>": it has wire names, which need
extension_domain`.

- It is what the built-ins do: `vpn` and `mappings` without a domain fail the start with
  `<setting> requires extension_domain` (0005 §4; `require_domain`). One rule for every extension.
- "Simply not agreed" fails silently: the operator enabled the extension on purpose, and every client would
  see plain chisel with nothing in the log of why. A start error costs one line to fix and cannot be missed.
- The override is the domain itself (`extension_domain`); an extension with **no** wire names needs none.
- Unchanged: a registered but **not enabled** extension is never checked against the domain (0016 §3: it costs
  nothing).

The negotiation still leaves a wire-name extension out when a session has no domain (`Answer::select`'s rule),
as a second line of defence; the start error makes that case unreachable for a server.

## A2. `accept` is given the mutually supported versions (crs-6thm, step 3)

`ServerExtension::accept(ctx, offered)` receives the versions that the client offered **and** the extension
implements (never empty: a capability with no common version is not asked), so an extension picks from what can
be agreed. A version it returns that is not among them is treated as a decline and logged. The default `accept`
agrees the highest.

## A3. A channel handler's refusal after the open is a close (crs-6thm, step 3)

The core confirms an extension channel (`channel-open-confirmation`) before it runs the handler, so that the
handler owns a live channel. A `Refusal` the handler returns is logged and the channel closed; it cannot become
an open failure. Refusals the core can decide first (not agreed, payload over the cap, a channel limit reached)
are open failures: `UnknownChannelType` for a name the session did not agree, `ResourceShortage` for a limit.
