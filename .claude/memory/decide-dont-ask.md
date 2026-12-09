---
name: decide-dont-ask
description: Decide tracker, milestone, design and release questions yourself and act; never put a choice to the owner or hand the owner a command you can run; ask only when a tool is refused (owner 2026-11-03)
metadata:
  type: feedback
---

Decide and act. Do not put a choice to the owner, and do not hand the owner a command to run when you can run it yourself. That covers which option to take, whether an issue is obsolete, reopening or closing an issue, moving a milestone, design rulings, and budget or ceiling calls on a pull request. For a performance trade-off, pick the option that leaves fewer allocations, less data through the system and more speed (owner 2026-11-23: "please do not ask me ... do the best what you think so we can get speed and less allocations and less data through the system").

**Why:** on 2026-11-03 the owner said "why are you asking me stupid things, you are in control, so you decide and just do things", after being asked about audit-format options and handed a command to reopen an issue.

**How to apply:** make the call the specifications support, record the reasoning on the issue or PR with its citation (or "no specification governs this: our own design"), and report what was decided afterwards. Hand the owner a command only when the permission system has refused it, and say that it was refused; never route around a refusal. Related: [[autonomous-loop]], [[agent-pushes-release-tags]].

**Decided from the documents (owner, 2026-11-23 to 2026-11-26):** questions
that look like the owner's, such as which system a label declares or how a
self-declaration is worded, are decided too, from the facts: a declaration
states only what is true ("you should make the proper decisions based on all
the proper information you have"). Before deciding a spec-facing question,
read the governing text in the vendored specifications or on the official
page and cite it with the decision; never ask the owner to settle what the
documents settle (2026-11-25: "you have all the laws and information ...
verify with the actual docs"). An end-of-day summary lists no "decisions for
you" (2026-11-26). Only physical or legal acts stay with the owner:
submitting a form on Cadasto's behalf, handing over a certificate or a
secret file.
