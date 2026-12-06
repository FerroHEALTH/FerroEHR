---
name: podman-load-lock
description: workers that run containers or a kind cluster on the shared podman machine take turns through one lock file; how to take, hold and release it
metadata:
  type: feedback
---

Several workers share the one podman machine. A measured load step, a
deployment probe, a Kubernetes test on kind or a large seed takes the podman
lock first, so two of them never run side by side (the orchestrator, from
2026-11-16; briefs called it "the v6-common podman lock rule").

**How to apply:**
- The lock is `podman-load.lock` at the root of the session scratchpad, the
  one path every worker's brief names. Take it with `set -o noclobber`, then
  `echo <worker-id> > <scratchpad>/podman-load.lock`; if the write fails,
  another worker holds it.
- Wait with a bounded loop (`until … ; do sleep …; done`, with a limit),
  never `pgrep -f` on a string the loop itself contains.
- Hold it for one sweep at most: one probe run, one load step, one cluster
  test. Release it between steps, so other workers get their turn.
- On teardown, remove your containers and volumes (`rm -f -v`, or
  `docker compose down -v`) and your kind cluster, then remove the lock file.
- Builds, `cargo` runs and seeding a small fixture need no lock.
- A measured baseline additionally needs a quiet host
  ([[quiet-host-perf-runs]]); the lock alone does not make one.
