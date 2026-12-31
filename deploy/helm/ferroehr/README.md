# ferroehr

Pure-Rust, openEHR-conformant clinical data repository (ITS-REST 1.2.0 + AQL 1.2, development, unreleased). A single static binary that runs as a non-root, read-only-rootfs workload and connects to an EXTERNAL PostgreSQL 18 or 19 on separate logins: the clinical record, the identities and the migrations each on their own, so the login that serves requests can change no schema. The default NetworkPolicy narrows ingress to the serving ports but admits every source until networkPolicy.ingressFrom is set, and the default-deny egress policy is off (networkPolicy.egress.enabled). The chart refuses to render until config.deployment.profile names the posture: sandbox, which must not hold real patient data, or production (start from values-production.yaml).

![Version: 45.0.0-rc22](https://img.shields.io/badge/Version-45.0.0--rc22-informational?style=flat-square&logo=helm) ![Type: application](https://img.shields.io/badge/Type-application-informational?style=flat-square&logo=helm) ![AppVersion: 6.0.0-rc21](https://img.shields.io/badge/AppVersion-6.0.0--rc21-informational?style=flat-square&logo=helm)

FerroEHR is a pure-Rust openEHR Clinical Data Repository: ITS-REST 1.2.0 at the
API, AQL 1.2 as the query language (both development, unreleased), PostgreSQL 18 and 19 storage, shipped as a
single static binary. This chart deploys the server.

## Before you install: four things that surprise people

**This chart does not deploy a database.** It expects an **external PostgreSQL
18** (19.0 or newer) and will not start without one. Point it at your own
instance, a managed service, or a separate PostgreSQL chart, with a Secret for
each of its four logins ([Install](#install)).

**With no authentication mechanism configured, the server boots and answers
`401` to everything.** `auth.enabled` defaults to `true`, and a deployment with
no `[auth]` issuer and no Basic user has nothing to authenticate against.
That is fail-closed and deliberate: the alternative is an openEHR repository
serving patient data to anonymous callers. Configure a mechanism, or set
`config.auth.enabled: false` for a throwaway evaluation.

**The chart has no default posture.** It refuses to render until
`config.deployment.profile` names one, so no installation runs a posture it did
not choose. `sandbox` must not hold real patient data and names every missing
separation on its boot banner. `production` refuses to start until each
separation is made or accepted by name; the comment above the key in
`values.yaml` lists the ones these defaults leave open. The chart ships
`values-production.yaml`, an overlay that sets `production`, makes those
separations and accepts the plaintext pod listener behind a TLS ingress by
name; its comments name each example value to replace
(`helm pull --untar`, then `-f ferroehr/values-production.yaml`).

**A secret set in the wrong place fails the render on purpose.** See
[Secrets](#secrets): this chart refuses to put a credential in a ConfigMap
and says so, never quietly.

## Install

The chart is published as an **OCI artifact**. There is no chart repository
to add; `helm repo add` does not apply to this chart:

```console
helm install ferroehr oci://ghcr.io/ferrohealth/charts/ferroehr \
  --version 45.0.0-rc22 \
  --namespace ferroehr --create-namespace \
  --set config.deployment.profile=sandbox \  --set database.existingSecret=ferroehr-db \
  --set database.party.existingSecret=ferroehr-db-party \
  --set database.verifyExistingSecret=ferroehr-db-verify \
  --set migrations.job.existingSecret=ferroehr-db-migrate \
--set image.tag=6.0.0-rc21
```

The database has four logins, each with a Secret of its own, and the render is
refused while one is missing: the login that serves requests can change no
schema. The [book](https://ferroehr.eu/docs/latest/installation/kubernetes.html#the-four-database-logins)
has the commands that make them, on a new database and on one that ran on a single
login. A trial on one login sets `database.singleCredential=true` and
`database.existingSecret` alone.

`sandbox` is for a trial; a deployment holding patient data starts from
`values-production.yaml` instead.

OCI registries require Helm 3.8 or newer.

### Pin two versions, not one

They are independent SemVer lines and they move independently:

| What | Set with | This release |
|---|---|---|
| the **chart** (templates, defaults, this document) | `--version` | `45.0.0-rc22` |
| the **server image** | `image.tag` | `6.0.0-rc21` |

`appVersion` is the image the chart defaults to; pinning `image.tag` explicitly
is what keeps an upgrade of one from silently moving the other.

### Verify what you pulled

The chart carries two keyless Sigstore artifacts, and they answer different
questions. A **cosign signature:** who signed this:

```console
cosign verify ghcr.io/ferrohealth/charts/ferroehr:45.0.0-rc22 \
  --certificate-identity-regexp '^https://github\.com/FerroHEALTH/FerroEHR/\.github/workflows/publish-chart\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

A **SLSA build provenance attestation:** what source it was built from, and how:

```console
gh attestation verify oci://ghcr.io/ferrohealth/charts/ferroehr:45.0.0-rc22 \
  -R FerroHEALTH/FerroEHR
gh attestation verify oci://ghcr.io/ferrohealth/ferroehr:6.0.0-rc21 \
  -R FerroHEALTH/FerroEHR
```

`helm install --verify` does **not** apply: it reads a PGP `.prov` provenance
file, and this chart ships none, deliberately: keeping a long-lived
private key in CI is a worse posture than not having one. The two commands above
are what replace it.

### Your values file is validated

The chart ships a `values.schema.json`, so `helm install`, `upgrade`, `lint` and
`template` refuse a values file that misspells a key of the chart's own
vocabulary, gets a type wrong, or names a value outside the permitted set,
instead of rendering and ignoring it.

Everything under `config:` stays deliberately open: that vocabulary is the
**server's** (`app/ferroehr/assets/ferroehr.default.toml` lists it in full), it is validated by
the binary at boot, and duplicating it here would fork it. So a typo under
`config:` is caught when the pod starts, not when the chart renders.

## Secrets

Every value under `secrets:` is carried by a chart-managed Secret, and **how it
reaches the process differs by design**. A secret with a `*_file` sibling in the
server's configuration is **mounted read-only** at
`/etc/ferroehr-secrets/<config.path>`, and only the *path* is passed as an
environment variable, because an environment variable is readable through
`/proc/<pid>/environ` and inherited by every child process. The few keys with no
`*_file` sibling still pass their value as env; that is a gap in the
configuration tree, not a choice this chart made.

**Setting a secret under `config:` refuses to render.** Values under `config:`
become a ConfigMap, which is not a sensitive object: it is readable with
namespace read, collected by backup tooling that skips Secrets, and unencrypted
at rest even where Secret encryption is enabled. The refusal names the
`secrets:` key that carries the value safely.

**A secret with no `secrets:` route at all moves the whole configuration into the
Secret**, and then **no ConfigMap is created**. This is how a Helm-configured
Basic user's Argon2id hash is delivered. If your automation reads
`kubectl get configmap <release>`, read the Secret instead.

The classification is by **name shape**, not a fixed list, so a secret-looking
key added to the server's configuration tomorrow is caught without anyone
remembering to update this chart.

## Hardened by default

The pod runs as uid/gid 65532 with `runAsNonRoot`, an empty capability set,
`allowPrivilegeEscalation: false`, `readOnlyRootFilesystem: true`, and
`seccompProfile: RuntimeDefault`: the Pod Security Standards **Restricted**
profile. `automountServiceAccountToken` is off because the workload never calls
the Kubernetes API, and `enableServiceLinks` is off because the kubelet's
injected `FERROEHR_*` Service variables would otherwise collide with the
server's own configuration namespace and stop it booting.

A NetworkPolicy ships enabled, and it admits inbound traffic to the API (and
management) port only. **It narrows PORTS, not SOURCES, until you set
`networkPolicy.ingressFrom`**: an ingress rule with no `from` admits every
source, including other namespaces
([NetworkPolicies](https://kubernetes.io/docs/concepts/services-networking/network-policies/)),
so the shipped policy reads as default-deny while admitting everything on that
port. Set `ingressFrom` to your ingress controller, or set
`networkPolicy.ingressAllowAll=false` to have the chart refuse to render the
open state at all. And note that **none of it does anything unless your CNI
enforces NetworkPolicy**. Check yours; several do not.

## Demographic definitions and the party mapping

The server stores FerroEHR's default demographic definitions as it boots,
each one whose id the definition store does not hold, and with no mapping
key set `config.authz.party_binding` maps them: the professional `PERSON`
and `ROLE`, a care-team `GROUP`, the membership and representation
`PARTY_RELATIONSHIP` archetypes and the patient `PERSON`. SCIM Users,
Groups and representation work with no mapping key. A deployment with
templates of its own sets the mapping section that names them and lists
the files in `definitions.files`, which the `definitions` init container
stores before the server starts; the list is empty by default.

A deployment whose people log in under another identifier type sets the
`person` section, whose key carries that type:

```yaml
config:
  authz:
    party_binding:
      person:
        template:
          - template_id: openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0
            default: true
            key: { path: "/details[id2]/items[id3]", type: uuid }
            user_name: { path: "/details[id2]/items[id3]", type: scim_user_name }
            external_id: { path: "/details[id2]/items[id3]", type: scim_external_id }
```

Set the mapping before the first start: the binding side table is filled
under its digest then, and a server whose templates, selectors, role, group
or membership differ refuses to start until `ferroehr party-binding refill`
has run with every replica stopped. A key issuer (an `[auth.issuer.<name>.party]`
`identifier_issuer` or a `patients` issuer) added or removed in a rolling
upgrade needs neither: the replicas fill and retire its keys while they
serve.
The whole set is described at
<https://ferroehr.eu/docs/latest/installation/default-demographic-definitions.html>.

## FerroBRIDGE alongside the CDR

`bridge.enabled=true` deploys [FerroBRIDGE](https://github.com/FerroHEALTH/FerroBRIDGE),
the FHIR and openEHR bridge, as its own workload pointed at this release's CDR
Service (and at the chart's FerroTERM when `terminology.enabled` is set). It
needs three things the render refuses to go without: `bridge.cdr.oauth`, its
client credentials client (RFC 6749 §4.4) at an issuer the CDR's
`config.auth.issuer` lists, `bridge.cdr.existingSecret`, a Secret holding that
client's `client_secret`, and at least one peer in
`bridge.networkPolicy.ingressFrom`. FerroBRIDGE checks the caller of its
FHIRconnect operations, FHIR facade and operator API through `[auth]`
(`bridge.config.auth`), and a mapping set needs an `auth.issuer.<name>`
table or `auth.enabled = false` before it starts. A caller it admits
acts on the CDR with its credential, so the chart keeps it cluster-internal: a
ClusterIP Service, no Ingress, and a NetworkPolicy that admits only the peers
you name. Its mapping files come from a ConfigMap of yours
(`bridge.mappings.existingConfigMap` plus the keys in `bridge.mappings.files`);
FerroBRIDGE's own documentation is at
<https://ferrobridge.eu/docs/>.

### FerroBRIDGE's state store

The FHIR facade, the inbound intake and the operator API keep their state in
a PostgreSQL 19 database that every FerroBRIDGE replica shares, and the
render refuses to turn any of them on without one. The chart creates no
database. Create one and a role that owns it, then hand the chart the DSN:

```sh
psql -c "CREATE ROLE ferrobridge LOGIN PASSWORD '...'"
psql -c "CREATE DATABASE ferrobridge OWNER ferrobridge"
kubectl create secret generic ferrobridge-state \
  --from-literal=url='postgres://ferrobridge:...@db:5432/ferrobridge?sslmode=verify-full'
```

and set `bridge.state.existingSecret=ferrobridge-state`. FerroBRIDGE applies
its own migrations at start. If `bridge.networkPolicy.extraEgress` is in use,
add a rule that reaches the database.

The store seals what it keeps under keys in a second Secret. Name your own
in `bridge.state.seal.existingSecret`, or let the chart generate one at the
first install. The chart reuses that Secret on every upgrade and does not
delete it on uninstall (`helm.sh/resource-policy: keep`). **Back it up with
the database.** The store pins the lookup key, so a store whose keys are
lost, or replaced by new ones, cannot be read again.

The patient number each composition came in under is sealed with a key of its
own, in a third Secret: yours in `bridge.state.numbers.existingSecret`, or one
the chart generates and keeps the same way. Back it up too. A release that names
its own seal Secret has to name this one as well, or the render is refused.

With `bridge.config.facade.enabled` the render also needs
`bridge.config.facade.custodian` (the healthcare provider that holds the
records) and `bridge.config.identity_source`, whose endpoint is this
release's FerroPIX while `ferropix.enabled` is on.

## Requirements

Kubernetes: `>=1.36.0-0`

| Repository | Name | Version |
|------------|------|---------|
| oci://ghcr.io/ferrohealth/charts | ferropix | 0.6.18 |

> [!NOTE]
> Rows under `config.*` carry no description here on purpose. Those keys are the
> **server's**, not the chart's (the chart renders the `config` tree verbatim
> into `ferroehr.toml`), and they are documented once, in the configuration
> reference. Restating them here would fork two copies that drift. The same
> reasoning keeps the server's vocabulary out of `values.schema.json`: it types
> only the shape of the few `config.*` keys the chart branches on or ships a
> default for.
>
> That also means the table is not the boundary of what you can set: **any** key
> in the configuration reference is reachable as `config.<the.toml.path>`,
> whether or not it appears below.

## Memory

The in-memory copies and caches of one replica are capped, so their memory
has an upper bound: about 260 MiB with typical WebTemplates, and about
305 MiB when the WebTemplates are large and every held EHR carries access
settings. The default `resources.limits.memory` of `1Gi` leaves room for that
budget beside the connection pools and the request bodies. The table of every
copy and cache, its cap and the bytes it allows is the memory budget at
<https://ferroehr.eu/docs/latest/installation/configuration.html#memory-budget>,
and the `access_copy_size_bytes` and `cache_size_bytes` gauges report what
each one holds.

## Values

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| affinity | object | `{}` | Pod affinity/anti-affinity rules. Empty = none. |
| auth.caExistingSecret | string | `""` | Name of an existing Secret holding a PEM bundle of the certificate authorities the server trusts for its `[auth]` issuer (the metadata and the key set), beside the image's own roots: for an issuer behind a private PKI. The chart mounts the key as a file and names it in `[auth.tls]` as `caRevocation` says. Empty trusts the image's roots alone. |
| auth.caExistingSecretKey | string | `"ca.crt"` | Key within `caExistingSecret` carrying the PEM bundle. |
| auth.caRevocation | string | `"required"` | How the server checks a chain to that CA: `required` names it in `trust_roots_file`, so a connection opens only once a CRL or OCSP check cleared the chain and fails closed when no source answers; `none` names it in `trust_roots_without_revocation_file`, for a CA that publishes no revocation service, which the server names at its start. |
| autoscaling.behavior | object | `{}` | Scaling behaviour, passed through verbatim to `spec.behavior`. Empty leaves the documented defaults, which are already asymmetric in the right direction for a clinical API: scale-up is immediate, scale-down waits out a 300-second stabilization window so a traffic trough cannot tear down capacity that is about to be needed. Set this only to make it MORE conservative — e.g. a `scaleDown.policies` entry capping how many pods may go per minute (https://kubernetes.io/docs/tasks/run-application/horizontal-pod-autoscale/#configurable-scaling-behavior). |
| autoscaling.enabled | bool | `false` | Horizontal pod autoscaling. When on, the chart omits replicas and the HPA owns the count. |
| autoscaling.maxReplicas | int | `6` | Upper bound the HPA may scale to. |
| autoscaling.minReplicas | int | `2` | Lower bound the HPA may scale to. |
| autoscaling.targetCPUUtilizationPercentage | int | `75` | Target average CPU. 0 removes the metric; removing BOTH metrics is refused, since an HPA with none never scales. |
| autoscaling.targetMemoryUtilizationPercentage | int | `0` | Target average memory. 0 removes the metric. A CDR is usually CPU-bound, so this is off by default. |
| backup.activeDeadlineSeconds | int | `7200` | Hard ceiling on one dump, so a dump blocked on the database ends rather than overlapping the next schedule. |
| backup.audit.existingSecret | string | `""` | REQUIRED when the audit domain has its own DSN: Secret holding the audit BACKUP DSN — a read-only role on the audit schema in the database `database.audit` points at. The clinical backup DSN is not it: that one names the clinical database, which is not where this trail lives. |
| backup.audit.existingSecretKey | string | `"FERROEHR__DATABASE__AUDIT__URL"` | Key within `existingSecret` carrying that DSN. |
| backup.audit.persistentVolumeClaim | string | `""` | REQUIRED when the audit domain has its own DSN: an EXISTING PersistentVolumeClaim for the audit dumps, and a DIFFERENT one from every other domain's. The trail names patients and principals; it is the record of who read what, so give its volume its own audience. |
| backup.audit.schedule | string | `"45 2 * * *"` | Cron schedule for the audit dump (schema audit). Offset from the other two by default so no two dumps read a database in the same minute. Only read when `database.audit.existingSecret` is set; otherwise the trail travels with the clinical dump and no audit job renders. |
| backup.backoffLimit | int | `2` | Retries before a dump is declared failed. |
| backup.clinical.existingSecret | string | `""` | REQUIRED when enabled: Secret holding the clinical BACKUP DSN — a role read-only on the clinical schemas, and not the pool's credential: each domain's runtime role is revoked from the others, so a dump taken through it would be silently partial. |
| backup.clinical.existingSecretKey | string | `"FERROEHR__DATABASE__URL"` | Key within `existingSecret` carrying that DSN. |
| backup.clinical.persistentVolumeClaim | string | `""` | REQUIRED when enabled: the name of an EXISTING PersistentVolumeClaim the clinical dumps are written to, mounted at /backup. The chart creates no claim — its storage class, size, retention and who may read it are yours. |
| backup.clinical.schedule | string | `"15 1 * * *"` | Cron schedule for the clinical dump (schemas clinical, clinical_door and ext, plus audit while the audit domain shares this database). |
| backup.enabled | bool | `false` | Render the per-domain backup CronJobs: clinical, party, and audit when `database.audit.existingSecret` gives it a database of its own. Each rendered domain then needs its own `persistentVolumeClaim` below, or the render is refused. |
| backup.image.digest | string | `""` | Image digest (`sha256:…`); wins over `tag` entirely when set. |
| backup.image.pullPolicy | string | `"IfNotPresent"` | Pull policy. |
| backup.image.repository | string | `"ghcr.io/ferrohealth/ferroehr-postgres"` | Image carrying `pg_dump`. The project's own PostgreSQL 19 image, so the dump is taken by the same major version the server runs against. |
| backup.image.tag | string | `""` | Image tag. Empty falls back to .Chart.appVersion, as the server's does. |
| backup.nodeSelector | object | `{}` | Node selector for the dump pods. |
| backup.party.existingSecret | string | `""` | REQUIRED when enabled: Secret holding the party BACKUP DSN — a read-only role on the party schema, and a DIFFERENT role from the clinical one. This credential reads every identity the instance holds; treat it accordingly. |
| backup.party.existingSecretKey | string | `"FERROEHR__DATABASE__PARTY__URL"` | Key within `existingSecret` carrying that DSN. |
| backup.party.persistentVolumeClaim | string | `""` | REQUIRED when enabled: an EXISTING PersistentVolumeClaim for the party dumps, and a DIFFERENT one from every other domain's claim (two domains sharing a claim is refused at render). This is the volume that carries identifying data; give it the narrower audience. |
| backup.party.schedule | string | `"45 1 * * *"` | Cron schedule for the party dump (schemas party and party_door). Offset from the clinical one by default so no two dumps read the database in the same minute. |
| backup.podAnnotations | object | `{}` | Extra annotations on the dump pods. |
| backup.resources | object | `{}` | Resource requests/limits for the dump pods. |
| backup.startingDeadlineSeconds | int | `3600` | Seconds a dump that missed its scheduled time may still start in; past it the run is skipped and the next schedule stands (https://kubernetes.io/docs/concepts/workloads/controllers/cron-jobs/). |
| backup.timeZone | string | `""` | IANA time zone the schedules below are read in ("Europe/Amsterdam"). Empty leaves the kube-controller-manager's own zone, which is where an unqualified schedule drifts between clusters (KEP-3140, stable v1.27 — https://kubernetes.io/docs/concepts/workloads/controllers/cron-jobs/). |
| backup.tolerations | list | `[]` | Tolerations for the dump pods. |
| backup.ttlSecondsAfterFinished | int | `86400` | How long a finished dump's pod is kept for its logs. |
| bridge.affinity | object | `{}` | Affinity. |
| bridge.cdr.existingSecret | string | `""` | Name of an EXISTING Secret holding the client secret of FerroBRIDGE's OAuth client for this release's CDR, under the key `client_secret`. Required. The secret is mounted as a FILE and named by `client_secret_file` in config.toml, so it never enters the ConfigMap or the pod's environment. |
| bridge.cdr.oauth.audience | string | `""` | An `audience` parameter, for an authorization server that selects the CDR's audience by it. Empty sends none. |
| bridge.cdr.oauth.clientId | string | `""` | FerroBRIDGE's client identifier at that issuer (RFC 6749 §2.2). Required. |
| bridge.cdr.oauth.issuer | string | `""` | The issuer identifier of the authorization server, an https URL (RFC 8414 §2); FerroBRIDGE reads its token endpoint from the issuer's metadata. Required, and it must be a `config.auth.issuer` entry, or the render is refused: the CDR trusts no token of an issuer it does not list. |
| bridge.cdr.oauth.resource | string | `""` | A `resource` parameter (RFC 8707 §2), for an authorization server that selects the CDR by it. Empty sends none. |
| bridge.cdr.oauth.scope | string | `""` | The `scope` FerroBRIDGE asks for (RFC 6749 §3.3), the SMART `system/` scopes the CDR grants it. Empty sends none. |
| bridge.cdr.oauth.tokenEndpoint | string | `""` | The token endpoint (RFC 6749 §3.2), for an authorization server whose metadata FerroBRIDGE cannot read at `issuer`. Set, FerroBRIDGE requests its token here and reads no metadata; `issuer` still names the issuer the CDR trusts. |
| bridge.config | object | `{}` | Further FerroBRIDGE configuration, rendered into its config.toml beside the keys the chart writes (FerroBRIDGE's configuration reference: https://ferrobridge.eu/docs/operate/configuration.html). FerroBRIDGE refuses an unknown key at boot, so a typo here is a crash loop, not a silent default. Refused at render: `cdr.endpoint`, `server.listen`, `terminology` while `terminology.enabled` is on, `mappings.directory` while `mappings.existingConfigMap` is set, `state.url`, `state.url_file`, `state.seal` and `state.numbers`, which `bridge.state` writes, `hl7v2.enabled`, `hl7v2.listen`, `hl7v2.tls` and `hl7v2.plain`, which `bridge.hl7v2` writes, and any secret-shaped key (a password, a token, `cdm.url`, `state.url`), whose `_file` sibling takes a file you mount with `extraVolumes`. With `facade.enabled` the render needs `facade.custodian` (`name`, `identifier_system`, `identifier_value`) and `identity_source` (`pseudonym_domain`, `source_domains`); its `endpoint.url` is this release's FerroPIX while `ferropix.enabled` is on, and yours to name otherwise. A mapping set turns the FHIRconnect operations on, and FerroBRIDGE then refuses to start until an `auth.issuer.<name>` table names the issuer of its callers' tokens, or `auth.enabled` is false. |
| bridge.enabled | bool | `false` | Deploy FerroBRIDGE alongside the CDR. Needs `bridge.cdr.oauth`, a client of an issuer in `config.auth.issuer`, `bridge.cdr.existingSecret` with its client secret, and at least one `bridge.networkPolicy.ingressFrom` peer; the render is refused without any of them. |
| bridge.extraEnv | list | `[]` | Extra environment for FerroBRIDGE (escape hatch). |
| bridge.extraVolumeMounts | list | `[]` | Extra volume mounts for the FerroBRIDGE container. |
| bridge.extraVolumes | list | `[]` | Extra volumes for the FerroBRIDGE pod, such as a Secret holding a `_file` credential named in `config`. |
| bridge.hl7v2.enabled | bool | `false` | Open the HL7 v2 listener: port 2575 of the container, the Service `<release>-bridge-hl7v2` and a NetworkPolicy rule. Needs `config.facade.enabled`, `bridge.state` and a terminology server (`terminology.enabled`, or `config.terminology`), and at least one `ingressFrom` peer; the render is refused without any of them. Which application of which facility may send, and in which domain its patients are numbered, is not a value: you add each sender at FerroBRIDGE's operator API (`config.operator.enabled`), and until then every message is refused. |
| bridge.hl7v2.ingressFrom | list | `[]` | The networks or pods the senders connect from, raw NetworkPolicyPeer entries admitted to the HL7 v2 port and to no other. REQUIRED while `enabled`. The schema refuses an empty peer and an empty selector inside one. Name each sender as narrowly as its address allows, such as `{ipBlock: {cidr: 192.0.2.10/32}}`. |
| bridge.hl7v2.service.annotations | object | `{}` | Extra annotations, such as those of your load balancer. |
| bridge.hl7v2.service.externalTrafficPolicy | string | `"Local"` | `Local` keeps the address a sender connects from, which the NetworkPolicy and the sender's `source_cidrs` in FerroBRIDGE both read; only a node that runs FerroBRIDGE then answers. With `Cluster` every sender can arrive under the address of a node. Not used by `ClusterIP`. |
| bridge.hl7v2.service.nodePort | string | `nil` | The node port, with `NodePort` or `LoadBalancer`. Empty lets the cluster choose one. |
| bridge.hl7v2.service.port | int | `2575` | Service port. The container always listens on 2575. |
| bridge.hl7v2.service.type | string | `"ClusterIP"` | Service type: `ClusterIP` for senders inside the cluster, `LoadBalancer` or `NodePort` for senders outside it. |
| bridge.hl7v2.tls.existingSecret | string | `""` | Name of an EXISTING Secret with the listener's certificate chain (`tls.crt`), its private key (`tls.key`) and the CA the senders' client certificates chain to (`ca.crt`). With it every sender must present a client certificate. Empty, the listener speaks plain MLLP: anyone on the path can read and change the messages, and a sender is known by its network address alone. FerroBRIDGE reads a renewed certificate at its next start. |
| bridge.hl7v2.tls.minVersion | string | `"1.3"` | The oldest TLS version the listener speaks: `1.3`, or `1.2` for a sender that cannot speak TLS 1.3. |
| bridge.image.digest | string | `"sha256:e6eea7ed7786651b8c23f710e2fa3bf7d3a686450723f3589e1b93c3d4d928f1"` | Image digest (`sha256:…`); wins over `tag`. Pinned by default, so an install runs the exact image this chart was validated against. |
| bridge.image.pullPolicy | string | `"IfNotPresent"` | Pull policy. |
| bridge.image.repository | string | `"ghcr.io/ferrohealth/ferrobridge"` | FerroBRIDGE image repository. A separate product on its own release line (https://github.com/FerroHEALTH/FerroBRIDGE), BUSL-1.1 from the same Licensor as FerroEHR. |
| bridge.image.tag | string | `""` | Image tag. Empty falls back to the FerroBRIDGE release this chart is pinned to, never `.Chart.appVersion`, which is FerroEHR's line. A tag other than that pin is REFUSED while `digest` below is non-empty: the digest wins, so the tag would be inert. Clear `digest` to deploy a tag. |
| bridge.mappings.existingConfigMap | string | `""` | Name of an EXISTING ConfigMap holding the FHIRconnect mapping files FerroBRIDGE serves `$tofhir` and `$toopenehr` with. Empty means no mapping set: FerroBRIDGE starts, and those two operations answer 503. The templates each context names are fetched from this release's CDR at boot, so a template the CDR does not hold stops the start. |
| bridge.mappings.files | list | `[]` | The keys of `existingConfigMap` to mount, one file each. Required with `existingConfigMap`. Each key is mounted on its own (`subPath`), because a whole ConfigMap volume carries the kubelet's `..data` snapshot directories, which FerroBRIDGE's recursive walk reads as a second and third copy of every file and refuses as duplicate mapping names. A `subPath` mount does not follow later edits to the ConfigMap; the pod's rollout annotation hashes this list, not the ConfigMap's contents, so restart the workload after editing it. |
| bridge.networkPolicy.extraEgress | list | `[]` | Egress rules beyond the ones the chart writes (this release's CDR, its FerroTERM when that runs, and DNS). Raw NetworkPolicyEgressRule entries, for an upstream you name in `config`, such as an external terminology server. |
| bridge.networkPolicy.ingressFrom | list | `[]` | The peers admitted to FerroBRIDGE's port. REQUIRED: the render is refused while it is empty, because an ingress rule with no `from` admits every source, and with `config.auth.enabled` false FerroBRIDGE admits every caller. Raw NetworkPolicyPeer entries; the schema refuses an empty peer and an empty selector inside one, which would select every pod or every namespace. There is deliberately no admit-everything key. |
| bridge.nodeSelector | object | `{}` | Node selector. |
| bridge.podDisruptionBudget | object | `{"enabled":false,"minAvailable":1,"unhealthyPodEvictionPolicy":"AlwaysAllow"}` | Protect FerroBRIDGE during voluntary disruption. Off by default: the shipped `replicaCount` is 1, and a budget over a single pod blocks the drain it exists to survive. |
| bridge.podSecurityContext | object | `{"fsGroup":65532,"fsGroupChangePolicy":"OnRootMismatch","runAsGroup":65532,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"},"supplementalGroupsPolicy":"Strict"}` | Pod-level security context. Mirrors the server's. The user-namespace setting is NOT mirrored here: it is the release-wide `hostUsers` key. |
| bridge.preStopSleepSeconds | int | `5` | Lame-duck pause before SIGTERM, in seconds (0 disables): the same endpoint-propagation race the server's `preStopSleepSeconds` covers. |
| bridge.replicaCount | int | `1` | Replica count. Every replica shares the state store (`bridge.state`), so replicas are a throughput choice. Above 1, turn `podDisruptionBudget` below on. |
| bridge.resources | object | `{"limits":{"memory":"512Mi"},"requests":{"cpu":"50m","memory":"128Mi"}}` | Resource requests/limits. |
| bridge.securityContext | object | `{"allowPrivilegeEscalation":false,"capabilities":{"drop":["ALL"]},"privileged":false,"readOnlyRootFilesystem":true,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"}}` | Container-level security context. Mirrors the server's. |
| bridge.service.port | int | `8080` | Service port. The Service is always ClusterIP and the container always listens on 8080. |
| bridge.state.caConfigMap | string | `""` | An EXISTING ConfigMap holding the CA the database's certificate chains to, mounted at `/etc/ferrobridge/state-ca/ca.crt`. The DSN names it: `?sslmode=verify-full&sslrootcert=/etc/ferrobridge/state-ca/ca.crt`. Empty mounts none. |
| bridge.state.caConfigMapKey | string | `"ca.crt"` | Key WITHIN caConfigMap holding the PEM CA certificate. |
| bridge.state.existingSecret | string | `""` | Name of an EXISTING Secret holding the state store's DSN (`postgres://ferrobridge:...@host:5432/ferrobridge?sslmode=verify-full`; FerroBRIDGE refuses a DSN to a host on the network whose `sslmode` is short of `verify-full`). Mounted as a file and read through `[state] url_file`, so the DSN never enters the ConfigMap or the environment. |
| bridge.state.existingSecretKey | string | `"url"` | Key WITHIN existingSecret that holds the DSN. |
| bridge.state.numbers.existingSecret | string | `""` | Name of an EXISTING Secret holding the key the patient numbers are sealed under, the base64 of 32 random bytes (`openssl rand -base64 32`) and none of the `seal` keys. Required with `seal.existingSecret`; empty otherwise, the chart generates the key once, in a Secret it never deletes and reuses on every upgrade. Back it up with the database. |
| bridge.state.numbers.keys | list | `[{"id":"chart-1","secretKey":"numbers_key_chart_1"}]` | The keys, newest first, as in `seal.keys`: `secretKey` is the key WITHIN the numbers Secret. |
| bridge.state.seal.existingSecret | string | `""` | Name of an EXISTING Secret holding the state store's keys: the lookup key under `lookupKeySecretKey` and each seal key under its `keys[].secretKey`, each the base64 of 32 random bytes (`openssl rand -base64 32`). Empty: the chart generates the keys once, in a Secret it never deletes and reuses on every upgrade. Back that Secret up: the store pins the lookup key, so a store whose keys are lost cannot be read again. |
| bridge.state.seal.keys | list | `[{"id":"chart-1","secretKey":"seal_key_chart_1"}]` | The seal keys, newest first: `id` is the id every sealed row records and `secretKey` the key WITHIN the seal Secret holding its base64. The first key seals and every listed key opens what was sealed under it, so a rotation adds the new key first and keeps the old one. |
| bridge.state.seal.lookupKeySecretKey | string | `"lookup_key"` | Key WITHIN the seal Secret holding the lookup key, under which identifier values are stored as an HMAC. It never changes. |
| bridge.state.url | string | `""` | Inline DSN (DEV/TEST ONLY, it lands in a chart-managed Secret). Ignored when existingSecret is set. |
| bridge.strategy | object | `{}` | Deployment update strategy. Empty leaves the API default (`RollingUpdate`). |
| bridge.terminationGracePeriodSeconds | int | `20` | Termination grace period. FerroBRIDGE drains in-flight requests on SIGTERM for up to its own `server.shutdown_timeout` (10 s by default). |
| bridge.tolerations | list | `[]` | Tolerations. |
| bridge.topologySpreadConstraints | list | `[]` | Topology spread for FerroBRIDGE's pods. Empty uses the chart's default: one replica per node, `ScheduleAnyway`, scoped to the ReplicaSet being rolled. Set it to replace that wholesale. |
| bridge.usageReport.enabled | string | `nil` | FerroBRIDGE's usage report. Empty follows the top-level `usageReport.enabled`; true or false decides for FerroBRIDGE alone. The chart writes it into `[usage_report]` of config.toml, with the deployment `helm`, for a FerroBRIDGE release from 0.0.7 on; a release before it sends no report and refuses the section, so it gets none. |
| config.api.base_path | string | `"/ferroehr/rest/openehr/v1"` |  |
| config.api.body_limit | string | `"16MiB"` |  |
| config.audit.enabled | bool | `true` |  |
| config.auth.enabled | bool | `true` |  |
| config.database.connection_budget | int | `30` |  |
| config.deployment.profile | string | unset: the chart refuses to render |  |
| config.files | object | `{}` |  |
| config.management.base_path | string | `"/management"` |  |
| config.management.enabled | bool | `true` |  |
| config.server.caller_rate.burst | int | `2048` |  |
| config.server.caller_rate.requests_per_second | int | `1024` |  |
| config.server.max_concurrent_requests | int | `256` |  |
| config.telemetry.format | string | `"json"` |  |
| database.audit.existingSecret | string | `""` | Reference an existing Secret holding the DSN the audit repository is written through. The audit trail is not a pseudonymisation domain — it is the node's security-surveillance record, strictly outside the EHR content — but it is the one domain a deployment most often wants on its own server, which DSV Art. 4 Abs. 5 asks for. |
| database.audit.existingSecretKey | string | `"FERROEHR__DATABASE__AUDIT__URL"` | Key WITHIN it holding that DSN. Mounted as a file. |
| database.audit.migrateExistingSecret | string | `""` | Reference an existing Secret holding the DSN that PREPARES the database this domain lives in, when it is not the database `database.migrateExistingSecret` reaches (a migrator of THAT database). Mounted into the migration Job, which applies the schema there, and into the server, which verifies it there under `config.database.migrations=verify`. Empty: such a database is prepared on this domain's own DSN, which a DML-only role cannot do. |
| database.audit.migrateExistingSecretKey | string | `"FERROEHR__DATABASE__AUDIT__MIGRATE_URL"` | Key WITHIN migrateExistingSecret holding that DSN. Mounted as a file. |
| database.audit.url | string | `""` | Inline audit DSN (DEV/TEST ONLY). Ignored when `audit.existingSecret` is set. |
| database.audit.verifyExistingSecret | string | `""` | Reference an existing Secret holding the DSN the SERVER checks that database with under `config.database.migrations=verify`: a login of the role `ferroehr_verifier`, which only reads which migrations ran. The migration Job keeps `migrateExistingSecret`. Empty: the server uses that one too. |
| database.audit.verifyExistingSecretKey | string | `"FERROEHR__DATABASE__AUDIT__MIGRATE_URL"` | Key WITHIN verifyExistingSecret holding that DSN. Mounted as a file. |
| database.caConfigMap | string | `""` | An existing ConfigMap holding the CA certificate the database servers' certificates chain to, for DSNs carrying `?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt`. Mounted read-only at `/etc/ferroehr-db-ca` into the server, the migration Job and the backup CronJobs, every pod that opens a database connection. Empty mounts nothing; a CA the image already trusts needs no ConfigMap. |
| database.caConfigMapKey | string | `"ca.crt"` | Key WITHIN caConfigMap holding the PEM CA certificate; it lands as `/etc/ferroehr-db-ca/ca.crt`. |
| database.clinical.existingSecret | string | `""` | Reference an existing Secret holding the CLINICAL-role DSN (`postgres://ferroehr_clinical:...@host:5432/ferroehr`). Empty uses `database.existingSecret` / `database.url`. |
| database.clinical.existingSecretKey | string | `"FERROEHR__DATABASE__CLINICAL__URL"` | Key WITHIN it holding that DSN. Mounted as a file; only its PATH reaches the pod's environment. |
| database.clinical.migrateExistingSecret | string | `""` | Reference an existing Secret holding the DSN that PREPARES the database this domain lives in, when it is not the database `database.migrateExistingSecret` reaches (a migrator of THAT database). Mounted into the migration Job, which applies the schema there, and into the server, which verifies it there under `config.database.migrations=verify`. Empty: such a database is prepared on this domain's own DSN, which a DML-only role cannot do. |
| database.clinical.migrateExistingSecretKey | string | `"FERROEHR__DATABASE__CLINICAL__MIGRATE_URL"` | Key WITHIN migrateExistingSecret holding that DSN. Mounted as a file. |
| database.clinical.url | string | `""` | Inline clinical DSN (DEV/TEST ONLY — lands in a chart-managed Secret). Ignored when `clinical.existingSecret` is set. |
| database.clinical.verifyExistingSecret | string | `""` | Reference an existing Secret holding the DSN the SERVER checks that database with under `config.database.migrations=verify`: a login of the role `ferroehr_verifier`, which only reads which migrations ran. The migration Job keeps `migrateExistingSecret`. Empty: the server uses that one too. |
| database.clinical.verifyExistingSecretKey | string | `"FERROEHR__DATABASE__CLINICAL__MIGRATE_URL"` | Key WITHIN verifyExistingSecret holding that DSN. Mounted as a file. |
| database.existingSecret | string | `""` | REQUIRED: an existing Secret holding the DSN of the clinical login. The secret's value must be a full `postgres://ferroehr_clinical:...@host:5432/ferroehr` (optionally `?sslmode=verify-full`). |
| database.existingSecretKey | string | `"FERROEHR__DATABASE__URL"` | Key WITHIN existingSecret that holds the DSN. This is a Secret key name, not an environment variable name: the chart mounts that key as a file and passes only its PATH as `FERROEHR__DATABASE__URL_FILE`, so the DSN never enters the pod's environment. The default spelling is kept for compatibility with existing Secrets created for the older env-borne arrangement. |
| database.migrateExistingSecret | string | `""` | Reference an existing Secret holding the DSN that PREPARES the schema (`postgres://ferroehr_migrator:...@host:5432/ferroehr`), for a server that applies its migrations itself (`config.database.migrations=apply`). |
| database.migrateExistingSecretKey | string | `"FERROEHR__DATABASE__MIGRATE_URL"` | Key WITHIN migrateExistingSecret holding that DSN. Mounted as a file; only its PATH reaches the pod's environment. |
| database.migrateUrl | string | `""` | Inline schema-preparation DSN (DEV/TEST ONLY — lands in a chart-managed Secret). Ignored when migrateExistingSecret is set. |
| database.party.existingSecret | string | `""` | REQUIRED: an existing Secret holding the PARTY-role DSN (`postgres://ferroehr_party:...@host:5432/ferroehr`), a different credential from `database.existingSecret`. |
| database.party.existingSecretKey | string | `"FERROEHR__DATABASE__PARTY__URL"` | Key WITHIN it holding that DSN. Mounted as a file. |
| database.party.migrateExistingSecret | string | `""` | Reference an existing Secret holding the DSN that PREPARES the database this domain lives in, when it is not the database `database.migrateExistingSecret` reaches (a migrator of THAT database). Mounted into the migration Job, which applies the schema there, and into the server, which verifies it there under `config.database.migrations=verify`. Empty: such a database is prepared on this domain's own DSN, which a DML-only role cannot do. |
| database.party.migrateExistingSecretKey | string | `"FERROEHR__DATABASE__PARTY__MIGRATE_URL"` | Key WITHIN migrateExistingSecret holding that DSN. Mounted as a file. |
| database.party.url | string | `""` | Inline party DSN (DEV/TEST ONLY). Ignored when `party.existingSecret` is set. |
| database.party.verifyExistingSecret | string | `""` | Reference an existing Secret holding the DSN the SERVER checks that database with under `config.database.migrations=verify`: a login of the role `ferroehr_verifier`, which only reads which migrations ran. The migration Job keeps `migrateExistingSecret`. Empty: the server uses that one too. |
| database.party.verifyExistingSecretKey | string | `"FERROEHR__DATABASE__PARTY__MIGRATE_URL"` | Key WITHIN verifyExistingSecret holding that DSN. Mounted as a file. |
| database.singleCredential | bool | `false` | Run everything on the one login of `existingSecret` or `url`, for a trial without patient data: the server then applies its migrations itself, so the login that serves requests can change the schema, and no migration Job runs. |
| database.url | string | `""` | Inline DSN (DEV/TEST ONLY — lands in a chart-managed Secret). Leave empty and use existingSecret in production. Ignored when existingSecret is set. |
| database.verifyExistingSecret | string | `""` | REQUIRED: an existing Secret holding the DSN the SERVER checks the schema with under `config.database.migrations=verify`: a login of the role `ferroehr_verifier`, which only reads which migrations ran, so that the serving pod holds no credential that can change the schema. Used in place of `migrateExistingSecret`; the migration Job has its own (`migrations.job.existingSecret`). |
| database.verifyExistingSecretKey | string | `"FERROEHR__DATABASE__MIGRATE_URL"` | Key WITHIN verifyExistingSecret holding that DSN. Mounted as a file. |
| definitions.files | list | `[]` | The definitions to load, in order: each `name` a file name ending in `.opt` (an OPT 1.4 template) or `.adls` (an ADL 2 archetype or template, its parents and slot fillers first) and its `content`. |
| extraEnv | list | `[]` | Extra raw env vars (list of {name,value} or {name,valueFrom}). Escape hatch for anything not surfaced above (array-valued keys via comma-separated values, one-off FERROEHR_* overrides). |
| extraEnvFrom | list | `[]` | Extra envFrom sources (configMapRef/secretRef). |
| extraVolumeMounts | list | `[]` | Mounts for extraVolumes, in the server container. |
| extraVolumes | list | `[]` | Extra volumes / volumeMounts (e.g. an external secret store for the PGP key). |
| ferropix.config.server.base_path | string | `""` | FerroPIX's `[server] base_path`, read here to build the FHIR base the CDR is pointed at. |
| ferropix.enabled | bool | `true` | Deploy FerroPIX beside the CDR and point config.pixm at it. |
| ferropix.image.digest | string | `"sha256:7d3e3e8329efc01d96bd549d0b8f3e9e25ccd4f1010fae049326997e2fc45862"` | FerroPIX image digest of release `tag`. Pinned here so the image this chart deploys is stated by this chart. |
| ferropix.image.tag | string | `"0.0.79"` | The FerroPIX release the pinned `digest` belongs to. The dependency chart deploys the digest, and the Artifact Hub entry names this tag. |
| ferropix.service.port | int | `8080` | FerroPIX's Service port, read here to build the FHIR base the CDR is pointed at. |
| ferropix.usageReport.enabled | bool | `true` | FerroPIX's own usage report switch, read by the dependency chart. A dependency chart cannot read this chart's `usageReport.enabled`, so with that set to false, set this false too: the render refuses the pair `usageReport.enabled=false` and `ferropix.usageReport.enabled=true`. |
| fullnameOverride | string | `""` | Override the full resource name. |
| hostUsers | bool | `false` | Run the pods in their own USER NAMESPACE, so container UIDs map to unprivileged host UIDs and a container escape lands as nobody rather than as the UID it ran under (KEP-127, stable v1.36 — the reason this chart's kubeVersion floor is 1.36). `false` here is the Kubernetes field spelling and means user namespaces are ON; set it to `true` to share the host's user namespace, which is the API default.  Set it to `true` if your nodes cannot support it. The requirement is a node-level one the chart cannot check: a Linux node whose container runtime implements it (containerd >= 2.0 or CRI-O >= 1.25) with idmap-mount support in the kernel. On a node without it the pod does not start — a loud failure, not a silent downgrade (https://kubernetes.io/docs/tasks/configure-pod-container/user-namespaces/). The FerroPIX dependency reads its own `ferropix.hostUsers` (false by default), so set that to `true` as well. |
| image.digest | string | `""` | Image digest (`sha256:…`). Set it and the pod runs `repository@digest`, ignoring `tag` entirely: a digest is what the provenance attestation is made over, so deploying by digest is what makes verification bind to the running image. A tag can be moved afterwards; a digest cannot. |
| image.pullPolicy | string | `"IfNotPresent"` | Pull policy. IfNotPresent + an immutable pinned tag/digest in production. |
| image.repository | string | `"ghcr.io/ferrohealth/ferroehr"` | Image repository. Multi-arch distroless (gcr.io/distroless/cc-debian13:nonroot base). |
| image.tag | string | `""` | Image tag. Empty string falls back to .Chart.appVersion. Pin a version in production, never `latest` — and prefer `digest` below, which a tag cannot be substituted for once it is set. |
| imagePullSecrets | list | `[]` | imagePullSecrets for private registries. |
| ingress.annotations | object | `{}` | Ingress annotations (TLS issuer, body size, timeouts — controller-specific). |
| ingress.backendTlsAnnotations | object | `{}` | Annotations added to the Ingress only while config.server.tls is set: how your controller is told the backend speaks HTTPS, which is controller-specific (ingress-nginx: `nginx.ingress.kubernetes.io/backend-protocol: HTTPS`). The render is refused while server TLS and the Ingress are both on and this is empty, because the controller would otherwise send plain HTTP to a TLS listener. |
| ingress.className | string | `""` | IngressClass name. Empty leaves the cluster default to apply. |
| ingress.enabled | bool | `false` | Create an Ingress. TLS termination belongs here (or at a gateway). |
| ingress.hosts[0].host | string | `"ferroehr.example.com"` |  |
| ingress.hosts[0].paths[0].path | string | `"/ferroehr"` |  |
| ingress.hosts[0].paths[0].pathType | string | `"Prefix"` |  |
| ingress.tls | list | `[]` | TLS blocks, passed through verbatim. |
| metrics.enabled | bool | `false` | Add prometheus.io scrape annotations to the pods. |
| metrics.grafanaDashboard.enabled | bool | `false` | Ship the default "FerroEHR — service overview" Grafana dashboard as a ConfigMap labelled `grafana_dashboard: "1"`, the label the Grafana Helm chart's dashboard sidecar (and therefore kube-prometheus-stack) discovers and auto-imports. The sidecar searches its own release namespace unless its `sidecar.dashboards.searchNamespace` says otherwise. |
| metrics.grafanaDashboard.folder | string | `"FerroEHR"` | Value for the `grafana_folder` annotation. Applied only when the sidecar's `folderAnnotation` feature is configured; harmless otherwise. |
| metrics.serviceMonitor.enabled | bool | `false` | Render a Prometheus Operator ServiceMonitor. Needs the monitoring.coreos.com CRDs installed, or the install fails on an unknown kind. |
| metrics.serviceMonitor.interval | string | `"30s"` | Scrape interval / timeout. |
| metrics.serviceMonitor.labels | object | `{}` | Extra labels, for the `serviceMonitorSelector` your Prometheus matches on. |
| metrics.serviceMonitor.namespace | string | `""` | Namespace for the ServiceMonitor; empty = the release namespace. |
| metrics.serviceMonitor.scrapeTimeout | string | `"10s"` | Per-scrape timeout. Must be shorter than the interval. |
| migrations.job.activeDeadlineSeconds | int | `600` | Hard ceiling on the migration step, all its retries included. It holds the five minutes a migration waits for a lock and leaves as long for the work; raise it for a large store, and `helm upgrade --timeout` above it. |
| migrations.job.backoffLimit | int | `3` | Retries before the Job (and therefore the release) is declared failed. |
| migrations.job.enabled | bool | `true` | Run the migrations as a pre-install/pre-upgrade hook Job under the migrator DSN. Off, something else has to run `ferroehr db migrate` before the server starts. It never runs with `database.singleCredential`. |
| migrations.job.existingSecret | string | `""` | REQUIRED when enabled: an existing Secret holding the MIGRATOR DSN (`postgres://ferroehr_migrator:...@host:5432/ferroehr`). Deliberately a different credential from the `database.*` ones, which the serving pod holds. |
| migrations.job.existingSecretKey | string | `"FERROEHR__DATABASE__URL"` | Key WITHIN existingSecret holding the migrator DSN. Mounted as a file; only its PATH reaches the pod's environment. |
| migrations.job.nodeSelector | object | `{}` | Node selector for the migration pod. |
| migrations.job.podAnnotations | object | `{}` | Extra annotations on the migration pod. |
| migrations.job.resources | object | `{}` | Resource requests/limits for the migration pod. |
| migrations.job.tolerations | list | `[]` | Tolerations for the migration pod. |
| migrations.job.ttlSecondsAfterFinished | int | `600` | How long the finished Job's pod is kept for its logs. |
| nameOverride | string | `""` | Override the chart name portion of resource names. |
| networkPolicy.egress.database | object | `{"port":5432,"to":[]}` | The database, which is NOT optional: the server cannot pass readiness without it. Rendering an egress policy with no database destination is a refusal, not a warning (see the template) — an egress policy that forgets the DSN is a total outage that looks like a database failure. `to` takes raw NetworkPolicyPeer entries: a `podSelector`/ `namespaceSelector` for an in-cluster database, or an `ipBlock` for a managed one. `port` is the DSN's port. |
| networkPolicy.egress.enabled | bool | `false` | Refuse all outbound traffic except DNS, `database` and `rules`. |
| networkPolicy.egress.rules | list | `[]` | Every other destination, as raw NetworkPolicyEgressRule entries — one per integration you have switched on. See the book's table. |
| networkPolicy.enabled | bool | `true` | Install a NetworkPolicy that admits inbound traffic to the API (and management) port and nothing else. Strongly recommended for a PHI workload — but it narrows PORTS unconditionally and SOURCES only when `ingressFrom` is set, so "networkPolicy.enabled=true" alone is not a source restriction. |
| networkPolicy.ingressAllowAll | bool | `true` | Admit every source while `ingressFrom` is empty — which is the posture this chart SHIPS, stated as a value rather than left implicit in an empty list. Set it to `false` to make "no open ingress" a machine-checked fact: with `ingressFrom` still empty the render is then REFUSED instead of quietly producing a policy that admits everything while reading as default-deny. It only decides the empty case — a non-empty `ingressFrom` always narrows. |
| networkPolicy.ingressFrom | list | `[]` | Ingress `from` selectors admitted to the API port. Empty means the rule carries no `from` at all, and a NetworkPolicy ingress rule without `from` admits EVERY source — other namespaces and off-cluster clients included, not just this namespace (https://kubernetes.io/docs/concepts/services-networking/network-policies/). Only the port list is narrowed in that state, so SET this to your ingress-controller namespace/pods for a PHI workload. |
| nodeSelector | object | `{}` | Scheduling. |
| podAnnotations | object | `{}` | Extra annotations on the pod template. Note a change here rolls the Deployment. |
| podDisruptionBudget.enabled | bool | `true` | Protect availability during voluntary disruption (drains, upgrades). |
| podDisruptionBudget.minAvailable | int | `1` | Pods that must stay available. Used only when maxUnavailable is unset. |
| podDisruptionBudget.unhealthyPodEvictionPolicy | string | `"AlwaysAllow"` | Whether a node drain may evict pods that are already unhealthy. `AlwaysAllow` is the documented recommendation; the alternative, `IfHealthyBudget`, is the API default and makes a drain wait for pods to become healthy first — which never completes when they are unhealthy because of the drain itself. |
| podLabels | object | `{}` | Extra pod labels / annotations. |
| podSecurityContext.fsGroup | int | `65532` | Supplemental group owning mounted volumes, so a non-root process can read them. |
| podSecurityContext.fsGroupChangePolicy | string | `"OnRootMismatch"` | Only chown volumes whose ownership differs, avoiding a full relabel on every mount. |
| podSecurityContext.runAsGroup | int | `65532` | GID to run as. |
| podSecurityContext.runAsNonRoot | bool | `true` | Refuse to start as root (pod level). Required by the restricted profile. |
| podSecurityContext.runAsUser | int | `65532` | UID to run as (pod level). 65532 is the distroless nonroot user. |
| podSecurityContext.seccompProfile.type | string | `"RuntimeDefault"` | Seccomp profile. RuntimeDefault is required by the restricted profile. |
| podSecurityContext.supplementalGroupsPolicy | string | `"Strict"` | Whether the groups in the IMAGE's /etc/group are merged into the process's supplemental groups. `Strict` uses only the groups this manifest names, so a group baked into an image cannot silently widen file access (KEP-3619, stable v1.35; https://kubernetes.io/docs/tasks/configure-pod-container/security-context/). |
| preStopSleepSeconds | int | `5` | Lame-duck pause before SIGTERM, in seconds (0 disables). Endpoint removal and SIGTERM happen concurrently on pod deletion, so without a pause a terminating pod can still be sent requests. Uses the native `preStop.sleep` action (this image has no shell, so an exec hook cannot run). Must stay comfortably under terminationGracePeriodSeconds: the sleep runs INSIDE that budget and the server still needs its own drain window after it. |
| probes.liveness.failureThreshold | int | `3` | Liveness probe: consecutive failures before the pod is acted on. |
| probes.liveness.initialDelaySeconds | int | `10` | Liveness probe: delay before the first check. |
| probes.liveness.periodSeconds | int | `15` | Liveness probe: seconds between checks. |
| probes.liveness.timeoutSeconds | int | `3` | Liveness probe: per-check timeout. |
| probes.readiness.failureThreshold | int | `3` | Readiness probe: consecutive failures before the pod is acted on. |
| probes.readiness.initialDelaySeconds | int | `5` | Readiness probe: delay before the first check. |
| probes.readiness.periodSeconds | int | `10` | Readiness probe: seconds between checks. |
| probes.readiness.timeoutSeconds | int | `3` | Readiness probe: per-check timeout. |
| probes.startup.enabled | bool | `true` | Startup probe. Gives a slow first boot (migrations) room before liveness applies. |
| probes.startup.failureThreshold | int | `30` | Startup probe: consecutive failures before the pod is acted on. |
| probes.startup.initialDelaySeconds | int | `5` | Startup probe: delay before the first check. |
| probes.startup.periodSeconds | int | `5` | Startup probe: seconds between checks. |
| probes.startup.timeoutSeconds | int | `3` | Startup probe: per-check timeout. |
| recovery.journalExistingClaim | string | `""` | Name of an existing PersistentVolumeClaim the journal is written to. Its volume is on other storage than the database's, or the two are lost together. The chart mounts it and names it as `config.recovery.journal_dir`. Empty keeps no journal. |
| recovery.journalShared | bool | `false` | Whether many nodes can write to that volume at once (access mode `ReadWriteMany`). Every replica writes to it, and during a rolling update the new pod beside the old one, so without it the chart renders one replica under `strategy.type: Recreate` alone. |
| recovery.keyExistingSecret | string | `""` | Name of an existing Secret holding the key the journal is sealed with, 32 random bytes in base64 (`openssl rand -base64 32`). Keep a copy outside the cluster and outside the backups. The chart mounts it as `config.recovery.key_file`. |
| recovery.keyExistingSecretKey | string | `"journal-key"` | Key within `keyExistingSecret` carrying the journal's key. |
| replicaCount | int | `2` | Number of replicas (ignored when autoscaling.enabled is true). |
| resources | object | `{"limits":{"cpu":"2","ephemeral-storage":"1Gi","memory":"1Gi"},"requests":{"cpu":"250m","ephemeral-storage":"128Mi","memory":"256Mi"}}` | Resource requests/limits. Sized for a modest API replica; tune for load. ephemeral-storage is bounded too: the container writes only logs/tmp (the root filesystem is read-only), and an unbounded default would let runaway local writes evict the pod's node neighbours (https://kubernetes.io/docs/concepts/configuration/manage-resources-containers/#setting-requests-and-limits-for-local-ephemeral-storage). |
| secrets.auditFhirFeedUrl | string | `""` | FHIR base URL of the external Audit Record Repository for [audit.fhir_feed.endpoint] (may carry basic-auth credentials in its userinfo) → FERROEHR__AUDIT__FHIR_FEED__ENDPOINT__URL env: audit.fhir_feed.endpoint.url has no `*_file` sibling either. |
| secrets.basicUserPasswordHashes | object | `{}` | Argon2id password hashes for [[auth.basic.users]], keyed by user-id. Each is MOUNTED as /etc/ferroehr-secrets/auth.basic.users.<user>.password_hash and the chart injects the matching `password_hash_file` into the rendered TOML. Declare the user itself — `user` — under config.auth.basic.users; a user-id with no matching entry is a render error. A hash under `config:` is refused: it would reach the ConfigMap. |
| secrets.ehrIndexClientSecret | string | `""` | The client secret of the identity source's OAuth2 grant ([pixm.endpoint.credentials.oauth]). MOUNTED as /etc/ferroehr-secrets/ehr_index.oauth.client_secret, and the chart injects the matching `client_secret_file` into the rendered TOML. Declare the grant itself (token_endpoint or issuer, client_id, scope) under config.pixm.endpoint.credentials.oauth; a secret with no such declaration is a render error. |
| secrets.multimediaAccessKeyId | string | `""` | S3 access key id for [record.multimedia.s3] → FERROEHR__RECORD__MULTIMEDIA__S3__ACCESS_KEY_ID env. Not a secret in the server's own model (it is reported unredacted by /management/env); prefer IRSA/Workload-Identity (leave empty) on cloud. |
| secrets.multimediaAzureAccountKey | string | `""` | Azure storage account key for [record.multimedia.azblob]. MOUNTED as /etc/ferroehr-secrets/multimedia.azblob.account_key (record.multimedia.azblob.account_key_file). Set the account itself as config.record.multimedia.azblob.account_name. At most one of this and multimediaAzureSasToken. |
| secrets.multimediaAzureSasToken | string | `""` | Azure shared access signature for [record.multimedia.azblob]. MOUNTED as /etc/ferroehr-secrets/multimedia.azblob.sas_token (record.multimedia.azblob.sas_token_file). |
| secrets.multimediaGcsCredential | string | `""` | Google Cloud service account key file (the JSON document, whole) for [record.multimedia.gcs]. MOUNTED as /etc/ferroehr-secrets/multimedia.gcs.credential (record.multimedia.gcs.credential_file). |
| secrets.multimediaSecretAccessKey | string | `""` | S3 secret access key for [record.multimedia.s3]. MOUNTED as /etc/ferroehr-secrets/multimedia.secret_access_key (record.multimedia.s3.secret_access_key_file). |
| secrets.signingKeyPassphrase | string | `""` | PGP key passphrase (config.signing.mode=pgp). MOUNTED as /etc/ferroehr-secrets/signing.key_passphrase (signing.key_passphrase_file). |
| secrets.terminologyClientSecret | string | `""` | The client secret of the terminology server's OAuth2 grant ([terminology.endpoint.credentials.oauth]). MOUNTED as /etc/ferroehr-secrets/terminology.server.oauth.client_secret, and the chart injects the matching `client_secret_file` into the rendered TOML (a path is not sensitive). Declare the grant itself — token_endpoint or issuer, client_id, scope — under config.terminology.endpoint.credentials.oauth; a secret with no such declaration is a render error. |
| securityContext.allowPrivilegeEscalation | bool | `false` | Block setuid/file-capability escalation. Required by the restricted profile. |
| securityContext.capabilities.drop[0] | string | `"ALL"` |  |
| securityContext.privileged | bool | `false` | Never true. A privileged container is effectively root on the node. |
| securityContext.readOnlyRootFilesystem | bool | `true` | Immutable root filesystem; writable paths are explicit emptyDir mounts. |
| securityContext.runAsNonRoot | bool | `true` | Refuse to start as root (container level). Required by the restricted profile. |
| securityContext.runAsUser | int | `65532` | UID to run as (container level). 65532 is the distroless nonroot user. |
| securityContext.seccompProfile.type | string | `"RuntimeDefault"` | Seccomp profile at container level. RuntimeDefault is required by the restricted profile. |
| service.annotations | object | `{}` | Extra annotations. |
| service.port | int | `8080` | Public API port. |
| service.tls.caExistingSecret | string | `""` | Name of an EXISTING Secret holding the CA that signed the server's certificate, in PEM. Give it a Secret that holds the CA certificate ALONE: every pod and the ServiceMonitor that reads it then reads no private key, and a ServiceMonitor in another namespace needs its own copy there. A cert-manager Certificate's Secret also carries `ca.crt`, but beside the server's private key; copy the CA out of it (trust-manager's Bundle, or by hand) rather than naming it here. |
| service.tls.caExistingSecretKey | string | `"ca.crt"` | The key in `caExistingSecret` holding the CA. |
| service.tls.caRevocation | string | `"required"` | How the viewer's CDR client checks a chain to that CA: `required` names it in `[cdr.tls] trust_roots_file`, so a connection opens only once a CRL or OCSP check cleared the chain; `none` names it in `trust_roots_without_revocation_file`. A cert-manager CA issuer publishes no CRL, so an in-cluster CA from it needs `none`. |
| service.trafficDistribution | string | `""` | Topology preference for how the Service picks an endpoint (KEP-4444, stable v1.33). Empty leaves the API default: spread across every ready endpoint cluster-wide. `PreferSameZone` (`PreferClose` is its older spelling) keeps traffic inside the client's zone while endpoints there are ready, which cuts cross-zone latency and inter-zone egress billing; `PreferSameNode` is stricter still. Both trade EVENNESS for locality — a zone with one replica and most of the callers will take most of the load — so it is off unless you have measured that you want it (https://kubernetes.io/docs/reference/networking/virtual-ips/#traffic-distribution). |
| service.type | string | `"ClusterIP"` | Service type. ClusterIP + an Ingress/gateway in front is the norm. |
| serviceAccount.annotations | object | `{}` | Extra annotations (e.g. IRSA/Workload-Identity role bindings for S3). |
| serviceAccount.automountServiceAccountToken | bool | `false` | The workload never calls the K8s API, so no token is mounted. |
| serviceAccount.create | bool | `true` | Create a dedicated ServiceAccount. |
| serviceAccount.name | string | `""` | Name to use; generated when empty. |
| strategy.rollingUpdate.maxSurge | int | `1` | Extra pods allowed above `replicaCount` while rolling. |
| strategy.rollingUpdate.maxUnavailable | int | `0` | Pods allowed to be unavailable while rolling. 0 = capacity never drops. |
| strategy.type | string | `"RollingUpdate"` | Rollout strategy. RollingUpdate with maxUnavailable 0 never drops capacity; Recreate takes the service down. |
| terminationGracePeriodSeconds | int | `30` | Termination grace period (audit/outbox drain has a 5s window in-binary). |
| terminology.affinity | object | `{}` | Affinity. |
| terminology.codeSystems.existingConfigMap | string | `""` | Serve code systems from an existing ConfigMap of FHIR JSON instead of the chart's own (the shaped seed and HL7's value set of the care roles). Empty means the chart renders its own. The pod's rollout annotation hashes the NAME you give here, not the ConfigMap's contents — the chart cannot read an object it does not own — so editing that ConfigMap propagates into the volume while every running pod keeps serving what it read at boot. Restart the workload yourself after such an edit (`kubectl rollout restart deployment/<release>-terminology`). With `bridge.enabled`, leave HL7's code system `v3-ParticipationType` out of yours: FerroTERM then loads its own copy and refuses to start on two. |
| terminology.codeSystems.mountPath | string | `"/etc/ferroterm/codesystems"` | Directory the code systems are mounted at, read-only; it is what `FERROTERM__TERMINOLOGY__CODE_SYSTEMS` names. With `bridge.enabled` the chart adds `/usr/share/ferroterm/hl7v2`, the HL7 version 2 tables and maps of the FerroTERM image, which FerroBRIDGE asks for. |
| terminology.defaultLanguage | string | `"en"` | Display language FerroTERM prefers when a concept carries several. |
| terminology.enabled | bool | `false` | Deploy FerroTERM alongside the CDR. |
| terminology.extraEnv | list | `[]` | Extra environment for FerroTERM (escape hatch). |
| terminology.failOnError | bool | `false` | What the CDR does when the terminology server cannot answer. `false` (the server's own shipped default) accepts the binding; `true` turns an unreachable server into a 422 refusal. No released openEHR text decides between the two. |
| terminology.image.digest | string | `"sha256:4bf813e57e35b3a5ccca2db2a1be1f8252e754750ec3528203b240b77d9aeed5"` | Image digest (`sha256:…`); wins over `tag`. Pinned by default, so an install runs the exact image this chart was validated against. |
| terminology.image.pullPolicy | string | `"IfNotPresent"` | Pull policy. |
| terminology.image.repository | string | `"ghcr.io/ferrohealth/ferroterm"` | FerroTERM image repository. A separate product on its own release line (https://github.com/FerroHEALTH/FerroTERM), BUSL-1.1 from the same Licensor as FerroEHR. |
| terminology.image.tag | string | `""` | Image tag. Empty falls back to the FerroTERM release this chart is pinned to — never `.Chart.appVersion`, which is FerroEHR's line. A tag other than that pin is REFUSED while `digest` below is non-empty: the digest wins, so the tag would be inert while the values file claimed otherwise. Clear `digest` to deploy a tag. |
| terminology.index.mountPath | string | `"/data/index"` | Directory the index claim is mounted at, read-only. Rendered as `FERROTERM__TERMINOLOGY__INDEX` only when a claim is named. |
| terminology.index.persistentVolumeClaim | string | `""` | Name of an EXISTING PersistentVolumeClaim holding a built index for a release you hold a licence for. Empty means the shaped seed is served alone. The chart provisions no storage and renders no build Job: build the index off-cluster with `ferroterm-build --rf2 <release.zip> --out <dir>` and fill the claim from that output. |
| terminology.logFormat | string | `"json"` | Log format (`json` or `pretty`), passed as `FERROTERM__TELEMETRY__FORMAT`. |
| terminology.logLevel | string | `"info"` | `RUST_LOG` filter for the terminology container. |
| terminology.networkPolicy.enabled | bool | `true` | Install a NetworkPolicy for FerroTERM. Unlike the CDR's and the viewer's, its ingress is narrowed by DEFAULT and there is no admit-everything state: the caller is known — the CDR's pods — so no value offers one. Egress admits DNS only. |
| terminology.networkPolicy.extraIngressFrom | list | `[]` | Further peers admitted to the terminology port, beside the CDR's pods. Raw NetworkPolicyPeer entries, for a caller you deliberately add (a FerroCKM instance, a migration job); read the licence note above first. No boolean opens this port the way `networkPolicy.ingressAllowAll` opens the CDR's — but a peer you add is admitted exactly as written, and an empty `namespaceSelector: {}` means every namespace. The values schema refuses an empty peer and an empty selector inside one for that reason. |
| terminology.nodeSelector | object | `{}` | Node selector. |
| terminology.podDisruptionBudget | object | `{"enabled":false,"minAvailable":1,"unhealthyPodEvictionPolicy":"AlwaysAllow"}` | Protect FerroTERM during voluntary disruption (drains, upgrades). Off by default: the shipped `replicaCount` is 1, and a budget over a single pod blocks the drain it exists to survive. Turn it on with more than one replica. Same shape and same defaults as the CDR's `podDisruptionBudget`. |
| terminology.podSecurityContext | object | `{"fsGroup":65532,"fsGroupChangePolicy":"OnRootMismatch","runAsGroup":65532,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"},"supplementalGroupsPolicy":"Strict"}` | Pod-level security context. Mirrors the server's; a second workload is where a hardened posture is most easily lost. The user-namespace setting is NOT mirrored here — it is the release-wide `hostUsers` key. |
| terminology.preStopSleepSeconds | int | `5` | Lame-duck pause before SIGTERM, in seconds (0 disables) — the same endpoint-propagation race the server's `preStopSleepSeconds` covers. |
| terminology.replicaCount | int | `1` | Replica count. FerroTERM serves a read-only index, so replicas are a throughput choice; each one loads its own copy, so mind the memory limit. Above 1, turn `podDisruptionBudget` below on: the pods spread across nodes by default, and nothing else keeps a drain from taking all of them. |
| terminology.resources | object | `{"limits":{"memory":"1536Mi"},"requests":{"cpu":"100m","memory":"256Mi"}}` | Resource requests/limits. The 1536Mi limit is the compose overlay's, and it is sized from FerroTERM's own figures: the SNOMED CT Netherlands edition is 889 MB resident, the International edition 702 MB, LOINC 170 MB; the shaped seed is a few megabytes. An index larger than the limit is an OOMKill during startup, so raise it before mounting a bigger edition. |
| terminology.securityContext | object | `{"allowPrivilegeEscalation":false,"capabilities":{"drop":["ALL"]},"privileged":false,"readOnlyRootFilesystem":true,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"}}` | Container-level security context. Mirrors the server's. |
| terminology.service.port | int | `8080` | Service port. The container always listens on 8080. |
| terminology.service.type | string | `"ClusterIP"` | Service type. ClusterIP deliberately: the CDR is the only caller. |
| terminology.strategy | object | `{}` | Deployment update strategy. Empty leaves the API default (`RollingUpdate`), EXCEPT when `index.persistentVolumeClaim` names a claim: a rolling update surges a second pod before the first goes away, and a ReadWriteOnce volume cannot attach to it on another node, so the chart renders `type: Recreate` there. Set `{type: RollingUpdate}` if your index volume is ReadOnlyMany. |
| terminology.terminationGracePeriodSeconds | int | `20` | Termination grace period. FerroTERM holds no write in flight; there is nothing to drain but in-flight lookups. |
| terminology.tolerations | list | `[]` | Tolerations. |
| terminology.topologySpreadConstraints | list | `[]` | Topology spread for FerroTERM's pods. Empty uses the chart's default — one replica per node, `ScheduleAnyway`, scoped to the ReplicaSet being rolled — which is the CDR's policy over this workload's own pods. Set it to replace that wholesale; a merge of two spreading policies is not one. |
| terminology.usageReport.enabled | string | `nil` | FerroTERM's usage report. Empty follows the top-level `usageReport.enabled`; true or false decides for FerroTERM alone. The chart passes it as `FERROTERM__USAGE_REPORT__ENABLED`, with the deployment `helm`. The chart mounts no state directory for it, and without one the pinned 0.3.3 keeps its report off. |
| terminology.wireCdr | bool | `true` | Point the CDR's `config.terminology` at the rendered Service. The chart injects `endpoint.url` and `on_error`, so the Service address and the workload answering it are one decision. Set it to false to run FerroTERM beside a CDR you wire yourself. While it is true the render refuses every values file that contradicts the injection: a `config.terminology.endpoint.url` of your own, and an `on_error` disagreeing with `failOnError` below. |
| tolerations | list | `[]` | Tolerations for tainted nodes. Empty = none. |
| topologySpreadConstraints | list | `[]` | Spread replicas across nodes. Empty does NOT mean "no spreading": it means the chart's own default constraint applies — one soft `maxSkew: 1` over `kubernetes.io/hostname`, so two replicas prefer two nodes and a node failure does not take the whole CDR with it. It is `ScheduleAnyway`, not `DoNotSchedule`, so a single-node or capacity-constrained cluster still schedules rather than leaving a pod Pending forever.  A non-empty list REPLACES that default entirely — give the full constraint, including its own `labelSelector`. Add a `topology.kubernetes.io/zone` constraint here if your cluster spans zones; the chart does not assume one (https://kubernetes.io/docs/concepts/scheduling-eviction/topology-spread-constraints/). |
| usageReport.enabled | bool | `true` | Send the usage report (on by default). false sends nothing. |
| viewer.affinity | object | `{}` | Affinity. |
| viewer.appKey.existingSecret | string | `""` | Name of an existing Secret holding the key the viewer seals its cookies with (Laravel for Rust's APP_KEY, `base64:` and 32 random bytes). Required while the viewer is enabled: without it the viewer refuses to start. |
| viewer.appKey.existingSecretKey | string | `"APP_KEY"` | Key within `appKey.existingSecret` carrying the APP_KEY. |
| viewer.auth.oidc.caExistingSecret | string | `""` | Name of an existing Secret holding a PEM bundle of the certificate authorities the viewer trusts for the issuer, beside the image's own roots: for an issuer behind a private PKI. The chart mounts the key as a file and names it in `[oidc.tls]` as `caRevocation` says. Empty trusts the image's roots alone. |
| viewer.auth.oidc.caExistingSecretKey | string | `"ca.crt"` | Key within `caExistingSecret` carrying the PEM bundle. |
| viewer.auth.oidc.caRevocation | string | `"required"` | How the viewer checks a chain to that CA: `required` names it in `trust_roots_file`, so a connection opens only once a CRL or OCSP check cleared the chain; `none` names it in `trust_roots_without_revocation_file`, for a CA that publishes no revocation service. |
| viewer.auth.oidc.clientId | string | `""` | OAuth2 client id. |
| viewer.auth.oidc.enabled | bool | `false` | Sign viewer users in at an OpenID Provider, FerroSMART in the family (the authorization-code flow with PKCE). |
| viewer.auth.oidc.issuer | string | `""` | Issuer URL (must be https for anything but local development). |
| viewer.enabled | bool | `false` | Deploy the viewer alongside the CDR. |
| viewer.existingSecret | string | `""` | Name of an existing Secret holding the viewer's OIDC client secret. The chart mounts that key as a FILE and passes only its path, so the credential never enters the pod's environment — the same discipline the server's DSN uses. |
| viewer.existingSecretKey | string | `"client_secret"` | Key within `existingSecret` carrying the client secret. |
| viewer.extraEnv | list | `[]` | Extra environment for the viewer (escape hatch). |
| viewer.image.digest | string | `""` | Image digest (`sha256:…`); wins over `tag` when set, exactly as the server's `image.digest` does. |
| viewer.image.pullPolicy | string | `"IfNotPresent"` | Pull policy. |
| viewer.image.repository | string | `"ghcr.io/ferrohealth/ferroehr-viewer"` | Viewer image repository. |
| viewer.image.tag | string | `""` | Image tag. Empty falls back to .Chart.appVersion, so the viewer and the server move together by default. |
| viewer.ingress.annotations | object | `{}` | Extra annotations for the viewer Ingress. |
| viewer.ingress.className | string | `""` | IngressClass name. |
| viewer.ingress.enabled | bool | `false` | Publish the viewer through an Ingress. The viewer is a human-facing web UI, so unlike the API this is the normal way to reach it. |
| viewer.ingress.hosts | list | `[]` | Hosts and paths. |
| viewer.ingress.tls | list | `[]` | TLS blocks. |
| viewer.log.format | string | `"json"` | How the viewer writes its log lines to stdout (`LOG_FORMAT`): `json` for a cluster log collector, as the server's `config.telemetry.format`. |
| viewer.log.level | string | `""` | The viewer's log level (`LOG_LEVEL`). Empty keeps `info`. |
| viewer.networkPolicy.enabled | bool | `true` | Install a NetworkPolicy for the viewer. Egress admits the CDR Service, DNS and, with OIDC on, the issuer on 443, and nothing else — the viewer is a REST client of the CDR by mandate, so that half is enforceable rather than aspirational. Ingress narrows the viewer's PORT unconditionally and its SOURCES only when `ingressFrom` is set. |
| viewer.networkPolicy.ingressAllowAll | bool | `true` | Admit every source while `ingressFrom` is empty — the posture this chart SHIPS for the viewer, stated as a value rather than left implicit in an empty list. Set it to `false` to have the render REFUSED while `ingressFrom` is empty, instead of quietly exposing the viewer to everything. It only decides the empty case — a non-empty `ingressFrom` always narrows. |
| viewer.networkPolicy.ingressFrom | list | `[]` | Ingress `from` selectors admitted to the viewer port. Empty means the rule carries no `from`, which admits EVERY source — other namespaces and off-cluster clients included (https://kubernetes.io/docs/concepts/services-networking/network-policies/). This is the human-facing login surface, so SET this to your ingress-controller namespace/pods. |
| viewer.nodeSelector | object | `{}` | Node selector. |
| viewer.podSecurityContext | object | `{"fsGroup":65532,"fsGroupChangePolicy":"OnRootMismatch","runAsGroup":65532,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"},"supplementalGroupsPolicy":"Strict"}` | Pod-level security context. Mirrors the server's; a second workload is where a hardened posture is most easily lost. The user-namespace setting is NOT mirrored here — it is the release-wide `hostUsers` key, because a posture that differs between two workloads of one release is a posture nobody can state. |
| viewer.preStopSleepSeconds | int | `5` | Lame-duck pause before SIGTERM, in seconds (0 disables) — the same endpoint-propagation race the server's `preStopSleepSeconds` covers. |
| viewer.replicaCount | int | `1` | Replica count. The viewer holds session state in process, so more than one replica needs sticky sessions at the ingress or users get logged out on a reroute; left at 1 deliberately. |
| viewer.resources | object | `{"limits":{"memory":"512Mi"},"requests":{"cpu":"50m","memory":"128Mi"}}` | Resource requests/limits. |
| viewer.securityContext | object | `{"allowPrivilegeEscalation":false,"capabilities":{"drop":["ALL"]},"privileged":false,"readOnlyRootFilesystem":true,"runAsNonRoot":true,"runAsUser":65532,"seccompProfile":{"type":"RuntimeDefault"}}` | Container-level security context. Mirrors the server's. |
| viewer.service.port | int | `3000` | Service port. The container always listens on 3000. |
| viewer.service.type | string | `"ClusterIP"` | Service type for the viewer. |
| viewer.signIn.basic | bool | `true` | Offer the CDR account form on the sign-in page: the user name and password of a CDR Basic user, which the CDR checks. With it off, `auth.oidc` must be enabled, or no one can sign in. |
| viewer.terminationGracePeriodSeconds | int | `20` | Termination grace period for the viewer. Shorter than the server's: it holds no write in flight and nothing to drain but in-flight page renders. |
| viewer.tolerations | list | `[]` | Tolerations. |
| viewer.url | string | `""` | The viewer's own address as a browser reaches it, `https://…` behind an Ingress (Laravel for Rust's APP_URL). The OIDC redirection endpoint is `<url>/auth/callback`. Required while the viewer is enabled. |

## More

Full deployment documentation, including the least-privilege database roles and
the observability wiring, is at
<https://ferroehr.eu/docs/latest/installation/kubernetes.html>.

----------------------------------------------
Autogenerated from chart metadata using [helm-docs v1.14.2](https://github.com/norwoodj/helm-docs/releases/v1.14.2)
