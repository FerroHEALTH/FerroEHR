# Serve the viewer over HTTPS

A proxy in front of the viewer ends TLS. The viewer itself serves plain HTTP
and has no TLS setting of its own. The CDR can end TLS itself
([Server](config-server.md)), and behind the proxy it does not have to.

<!-- toc -->

## With Docker: the Caddy overlay

Download `docker-compose.caddy.yml` and `Caddyfile` from the release beside
your `docker-compose.yml`, and start the [quickstart](compose.md) with both
files:

```shell
export FERROEHR_VIEWER_APP_KEY=$(openssl rand -base64 32)
docker compose -f docker-compose.yml -f docker-compose.caddy.yml up
```

The viewer is at `https://localhost/`, and the API at
`https://localhost/ferroehr/rest/openehr/v1`. Caddy signs for localhost with a
CA of its own, which your browser does not know. Export its certificate to
trust it:

```shell
docker compose -f docker-compose.yml -f docker-compose.caddy.yml \
  cp caddy:/data/caddy/pki/authorities/local/root.crt caddy-root.crt
```

For a public name, put these lines in a `.env` file beside the files. Caddy
then obtains the certificate and renews it. The name has to resolve to the
machine, and ports 80 and 443 have to be reachable from the internet.

```shell
FERROEHR_HOST=ehr.example.org
FERROEHR_BIND_HOST=0.0.0.0
```

The host is also the [system id](config-server.md#system_id-the-data-authoring-identity)
of new data. To keep the id a stack had before the overlay, add
`FERROEHR__API__SYSTEM_ID=localhost`, or the name it had.

The quickstart's credentials are for development. Replace them before you put
the stack on a public name ([Docker Compose](compose.md)).

What the overlay sets:

- **Ports.** Caddy publishes 80 and 443, and no other service publishes a port.
  It sends `/ferroehr/*` and `/.well-known/*` to the CDR and everything else to
  the viewer. The health and management surfaces have no route through it.
- **Forwarded headers.** Caddy replaces the `X-Forwarded-*` headers a client
  sends with its own. The viewer and the CDR believe them from `127.0.0.1`
  alone, the address Caddy has in the network namespace the three share.
- **The person's address.** The viewer names the address of the person it works
  for on each call to the CDR, and the audit trail records it.
- **Cookies.** The viewer's cookies are `Secure`.
- **The user.** Caddy runs as an ordinary user, `65532`, with no capability. The
  overlay lets such a user open ports 80 and 443 inside the shared namespace.
- **The log.** Caddy writes no access log and no line of a failed request,
  because both name the address of a page, and an address can name an EHR.

## With another proxy

An nginx, a load balancer or a Kubernetes ingress has to do the same:

- End TLS, and send `http` on to `https`.
- Pass the `Host` header on unchanged. The viewer refuses a host that is not
  the one of `APP_URL` or below it.
- Set `X-Forwarded-For` and `X-Forwarded-Proto`, and drop what the client sent
  under those names. The viewer reads no other forwarded header: it takes the
  host from `Host` and never from `X-Forwarded-Host`.
- Be the only way in. Keep the viewer's port and the CDR's port off every
  network a client can reach, because the hop behind the proxy is plain HTTP
  and carries session cookies.
- Keep the address of a request out of its log.

Then name the proxy in the viewer's file, and the proxy and the viewer in the
CDR's, each by its own address:

```toml
# the viewer's file
[server]
trusted_proxies = ["10.0.0.5"]
```

```toml
# the CDR's file: the proxy, and the viewer at 10.0.0.6
[server]
trusted_proxies = ["10.0.0.5", "10.0.0.6"]
forwarded_header = "x-forwarded-for"
```

With the Helm chart, name the ingress controller's address or pod network in
`config.server.trusted_proxies` for the CDR, and for the viewer in
`viewer.extraEnv`:

```yaml
viewer:
  extraEnv:
    - name: FERROEHR_VIEWER__SERVER__TRUSTED_PROXIES__0
      value: 10.42.0.0/16
```

A pod has no fixed address, so the chart names no viewer in the CDR's list, and
the audit trail then records the address of the viewer's pod for what a person
does in the viewer. Name the pod network in the CDR's list only when a
NetworkPolicy lets the ingress controller and the viewer alone reach the CDR.

Both lists are empty by default, and a forwarded header from any other address
is ignored. Without the viewer's entry the viewer takes every request for plain
`http`, and a refused form does not go back to its own page. Without the CDR's
entry the audit trail names the proxy as the address a request came from. Never
name a network that clients are in: whoever is in the list can claim any
address.

## The person's address in the audit trail

The viewer sends one address with every call it makes for a person, in
`X-Forwarded-For`: the one your proxy names when the viewer trusts that proxy,
and otherwise the address the connection came from. It never passes on what a
visitor wrote in that header. A call the viewer makes for nobody, such as the
check whether the CDR is up, carries no address.

The CDR records it as the person's network address when its `trusted_proxies`
holds the viewer. The record then holds what the trusted application stated,
because the CDR itself saw the viewer's connection. Without that entry it
records the address of the viewer.

The viewer has to reach the CDR directly for this. A proxy between the two
replaces the header.

## The viewer's own settings

Set `APP_URL` to the viewer's `https` address, and keep
`[session] secure_cookie` at its default, `true`.
