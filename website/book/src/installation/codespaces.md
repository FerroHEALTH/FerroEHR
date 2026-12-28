# Try it in Codespaces

A GitHub Codespace is a way to try FerroEHR: one click boots the
published images in your browser, with nothing installed on your machine.

[![Open in GitHub Codespaces](https://github.com/codespaces/badge.svg)](https://codespaces.new/FerroHEALTH/FerroEHR)

<!-- toc -->

## What you get

Creating a Codespace on the FerroEHR repository starts a container that pulls
the published quickstart images and runs `docker compose up` for you:

- the FerroEHR server with a preconfigured PostgreSQL 19 and the patient index
  FerroPIX,
- the viewer,
- the Swagger UI for the full REST API.

The stack boots automatically. When the terminal prints `FerroEHR is up.`,
open the **PORTS** panel and follow the forwarded ports:

| Port | What it serves |
|---|---|
| `8080` | the REST API, with the Swagger UI at `/ferroehr/rest/swagger-ui` |
| `3000` | the viewer |

Sign in with the quickstart credentials, `ferroehr` / `ferroehr`. From there
the [Getting started](../getting-started.md) walkthrough applies unchanged:
create an EHR, upload a template, commit a composition, and query it back
with AQL, either from the Swagger UI or with `curl` in the Codespace
terminal.

## What it is, and what it is not

The Codespace is a **tester sandbox** and runs the images the standalone
`docker-compose.yml` of the checkout names: on `main` the `:main` images, built
from `main`, and no release. It does not build the
checkout you opened it on: the `COMPOSE_FILE` environment variable inside the
container pins every `docker compose` command to that file, so the
repository's development override (which switches to from-source builds) does
not apply. To develop FerroEHR itself, use a local checkout as described
under [Repository development](compose-overlays.md#repository-development).

The Codespace runs on your own GitHub account. The smallest machine type
(2 cores, 8 GB) is enough, and GitHub's free monthly Codespaces allowance
covers a long evaluation. Stop or delete the Codespace when you are done;
a stopped Codespace restarts the stack automatically on resume.

## The hosted sandbox

A public demo runs at <https://sandbox.ferroehr.eu> as the second
zero-install path: no GitHub account needed, point any REST client at it
with the demo credentials `ferroehr` / `ferroehr`. The Swagger UI is at
`https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui`. So everyone knows
what it runs on and what to expect from it:

| | |
|---|---|
| Compute | one dedicated Hetzner Cloud CX33 (4 shared vCPU, 8 GB RAM, 80 GB NVMe SSD; Nuremberg, `eu-central`; €8.49/month net), running the published container images behind a Caddy proxy that terminates TLS |
| Database | a second, dedicated CX33 running the published `ferroehr-postgres` image (PostgreSQL 19), reachable only over a Hetzner private network, with no public database port |
| Data durability | none by design: **every night around midnight UTC the whole store is wiped and fresh demo data is seeded** |

The server does not scale to zero, so there is no cold start; it is still a
single small machine shared by every visitor. It is a demo, never a place for
real data.

The sandbox runs the latest release. While a major version is being prepared it
runs that version's release candidates, each put there by hand after its
release. `GET /ferroehr/rest/status` names the version it runs.

Create, change and delete whatever you like: the nightly reset returns the
sandbox to a small seeded corpus ([24 demo
EHRs](../getting-started.md#what-is-already-in-the-sandbox) with example
compositions, most from published CKM templates), so nothing you do needs cleaning
up and nothing you store survives the night.

## If the stack is not up

The boot log is in the terminal that ran `start-stack.sh`. To restart the
stack by hand:

```bash
bash .devcontainer/start-stack.sh
```

`docker compose ps` shows the services; the server is healthy when
`curl http://localhost:8080/health` answers `200`.
