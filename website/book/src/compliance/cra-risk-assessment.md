# CRA risk assessment

This page is the cybersecurity risk assessment Cadasto B.V., the manufacturer
of each tagged FerroEHR release, keeps under the Cyber Resilience Act
(Regulation (EU) 2024/2847). CRA Art. 13(2) has the manufacturer "undertake an
assessment of the cybersecurity risks associated with a product with digital
elements and take the outcome of that assessment into account during the
planning, design, development, production, delivery and maintenance phases".
Art. 13(3) says what the assessment holds: "an analysis of cybersecurity risks
based on the intended purpose and reasonably foreseeable use, as well as the
conditions of use", and an indication of "whether and, if so in what manner,
the security requirements set out in Part I, point (2), of Annex I are
applicable to the relevant product with digital elements and how those
requirements are implemented", and of how Part I point (1) and the
vulnerability handling of Part II are applied. Where a requirement does not
apply, Art. 13(4) asks for "a clear justification to that effect" in the
technical documentation. The assessment is point 3 of the technical
documentation of CRA Annex VII.

The page is versioned with the release: this book is frozen with every release
at `/docs/vX.Y.Z/`, so each release's documentation carries the assessment
that applied to it. The statuses below are those of revision 2 of the
assessment, 2026-10-07 (the table at the end lists the revisions).

<!-- toc -->

> [!WARNING]
> Every quotation is from the Official Journal text vendored in the repository
> at
> [`docs/law/eu/cra/text.html`](https://github.com/FerroHEALTH/FerroEHR/blob/main/docs/law/eu/cra/text.html)
> ([EUR-Lex](https://eur-lex.europa.eu/eli/reg/2024/2847/oj)); none of its
> three corrigenda touches Article 13 or the Annexes cited here. EHDS
> Art. 104 amends CRA Art. 13(4) and inserts Art. 32(5a); those changes are
> read from `docs/law/eu/ehds/text.html`. No conformity assessment has been
> carried out and no EU declaration of conformity exists. A status on this
> page describes the evidence the repository holds, never conformity.

## Scope and dates

- **The products assessed.** Each tagged release: the `ferroehr` binaries, the
  `ferroehr`, `ferroehr-viewer` and `ferroehr-postgres` images, the Helm chart
  and the source archive. The eleven `openehr-*` crates published on crates.io
  under MIT OR Apache-2.0 are products of their own; this page covers them only where
  a row says so.
- **Who the requirements bind.** Annex I Part I sets properties of the product,
  which the manufacturer ensures (CRA Art. 6(a), Art. 13(1)). Part II sets
  the manufacturer's processes; its chapeau reads "Manufacturers of products
  with digital elements shall:". A deploying organisation that runs an
  unmodified release is the addressee of neither.
- **When.** Annex I, Art. 13 and Art. 32 apply from 11 December 2027; Art. 14
  from 11 September 2026 (CRA Art. 71(2)). The assessment runs now so that
  the gaps are closed before that date.
- **The EHDS route.** Cadasto B.V. declares FerroEHR with FerroBRIDGE as an EHR
  system. For such a product, CRA Art. 32(5a), inserted by EHDS Art. 104(3),
  routes the Annex I conformity through the EHDS Chapter III procedure, and
  CRA Art. 13(4) as EHDS Art. 104(1) replaces it lets this assessment "be part
  of the risk assessment required by those Union legal acts". The
  [hazard log](hazard-log.md) is that EHDS-side assessment for FerroEHR's part
  of the logging component; the recording of FerroBRIDGE's FHIR facade
  accesses, from FerroBRIDGE 0.0.16, is documented with FerroBRIDGE's releases.
  The [technical documentation](https://ferrohealth.eu/docs/ehds/technical-documentation.html)
  carries both.

## The basis: intended purpose, use and environment

The [intended-purpose statement](intended-purpose.md) is the basis Art. 13(3)
asks for. In one paragraph: FerroEHR stores, versions and queries the
structured health records of one healthcare provider, serves them to that
provider's clinical applications through the openEHR REST API and AQL, and
records every access, two kinds of query
[without whose data they read](../audit.md#what-a-querys-record-does-not-name).
It runs one instance per organisation, self-hosted by
the organisation or hosted by Cadasto B.V. as a service, on a PostgreSQL 18 or 19
cluster provisioned for that instance, behind TLS, with users in the
organisation's identity provider. Its foreseeable misuse (the `sandbox`
profile holding real data, authentication off, a plaintext listener, several
organisations in one instance) is listed on that page with what the product
does against each.

**The assets** are those of the [threat model](../threat-model.md#assets):
the clinical payload, the demographic parties and their identifiers, the
EHR-to-subject link, the access log, the version history, the signing keys,
the credentials, instance separation and availability.

**The expected time in use** is longer than five years, so Cadasto B.V.
commits to keep publishing security fixes for at least five years after each
release, shipped only in the newest release, which is the one release
supported (CRA Art. 13(8) and (10);
[`SECURITY.md`](https://github.com/FerroHEALTH/FerroEHR/blob/main/SECURITY.md#supported-versions)
carries the reasoning, which is Annex VII point 4).

## How the risks were analysed

CRA Art. 3(37) defines a cybersecurity risk as "the potential for loss or
disruption caused by an incident", "expressed as a combination of the magnitude
of such loss or disruption and the likelihood of occurrence of the incident".
The analysis starts from the [threat model](../threat-model.md), which walks
eight trust boundaries (B1 to B8) and states the control and the residual risk
at each. The register below rates each risk on the intended purpose and the
shipped controls: the magnitude by the asset it reaches, the likelihood by
what an actor needs to cause it. The ratings are the manufacturer's judgement,
on three levels (high, medium, low).

| # | Risk | Magnitude | Likelihood with the shipped controls | Controls | Annex I Part I(2) |
|---|---|---|---|---|---|
| C1 | An unauthenticated caller reads or writes clinical data | high | low under the intended purpose; high when `auth.enabled = false` is misused under `sandbox` or accepted by name under `production` | authentication on by default with a boot refusal when no mechanism is configured; `production` refuses `auth.enabled = false` unless `auth_off` is accepted by name; per-request authorisation | (b), (d) |
| C2 | An authenticated caller reaches EHRs outside their remit | high | medium: the shipped `EHR_ACCESS` default is `open`, which `production` refuses unless accepted by name | RBAC, the access evaluator over per-EHR `EHR_ACCESS` and the access policy, which confines a patient to their own EHR; `production` refuses the role gate off (`rbac_off`) and an `open` `EHR_ACCESS` default (`open_ehr_access_default`) unless each is accepted by name; outside a caller's care relationships, access only on a justification the access policy names, with a stated reason that is recorded and shown to the patient, and an emergency lifting only what its `emergency_override` holds; every access recorded; an access fence per party in the clinical database, in both the shared and the separate database layout, so that once a withdrawal of a grant, role, scope, client, caller fact, representation, membership or login binding has answered, no write decided under the withdrawn grant can still land | (d), (l) |
| C3 | Data in transit is read or altered on the network | high | low behind a TLS ingress or with the server's TLS; high on a plaintext listener | rustls TLS 1.3 and mutual TLS, off by default; `production` refuses a plaintext main listener on a routable address and a separate plain-HTTP management listener unless `plaintext_listener` is accepted by name; the syslog audit feed sends over TLS only (`ihe-atna`); a boot warning on a plaintext routable bind | (e) |
| C4 | Someone with a database connection reads, rewrites or deletes data, bypassing the API | high | depends on the deploying organisation's database protection | least-privilege roles per domain; append-only versions; version signatures verified on read; the access log and the system audit records sealed in signed windows, their newest records (at most a minute and the frontier's lag) protected by the grants and the refused `UPDATE` and `DELETE` until sealed | (e), (f) |
| C5 | An access happens and the log does not show it, or the log is altered | high | low with an off-box sink: a write reserves its records in its own commit, and a stopped replica's reservations are reconciled (#5762); medium for `SELECT DISTINCT` and an aggregate over more than 10,000 parties, whose record says who asked and how many rows were served and [not whose data was read](../audit.md#what-a-querys-record-does-not-name) | every record written before its response and an access refused when it cannot be; refusals always recorded; `production` refuses audit off unless accepted; the signed seal windows of both audit logs, which report a change, removal or insertion inside a sealed window, the newest records (at most a minute and the frontier's lag) protected by the grants and the refused `UPDATE` and `DELETE` | (f), (l) |
| C6 | A national identifier or identifying content leaks into the clinical record, telemetry or a report | high | low | the data-minimisation pass over the subject reference and identified parties; log sanitising; reports with no identifiers | (e), (g) |
| C7 | A malformed or hostile payload crashes or corrupts the server | medium | low | memory-safe Rust with `unsafe` forbidden; overflow checks in release; fuzzed parsers; caught panics | (j), (k) |
| C8 | The service is made unavailable | high (clinical availability) | medium: an authorised caller holding resources is not defended against | admission limit with `503` shedding; rate limits; body, header and statement limits; replicas and a disruption budget | (h) |
| C9 | A vulnerable component ships in a release | high | medium | `cargo deny` advisories gate; image scan before tagging; daily re-scan; Dependabot; VEX for argued findings | (a) |
| C10 | A tampered artefact reaches a deployment | high | low | SLSA Build L3 provenance; SBOM attestations; signed tags; immutable releases; a signed chart | (f) |
| C11 | Data stays recoverable after the organisation removes it | medium | medium: the erase removes every schema and blob, and backups, WAL, replicas and the media stay the organisation's to remove | physical delete of EHRs; `ferroehr db erase` for all data and settings; the decommissioning page | (m) |
| C12 | An outbound integration sends more than its purpose needs, or to the wrong place | medium | low: every integration is off by default | the flows table below | (g), (i) |
| C13 | A holder of `[authz.rbac] admin_role`, or someone with a stolen administrator token, grants a client or a person more than the deploying organisation intends | high | medium: from 5.7.1 the operational policy (system clients, the backend and DEMOGRAPHIC client lists, the clients persons sign in through, the delegates that act for them and the system callers admitted without a scope, imports and exports, trusted systems and origins, change-feed readers, SCIM clients, federation agreements, just-in-time admission, Basic users' roles and scopes, and the subject-audit, access-service, import and identifier-read privileges) is data in the CDR that an administrator changes through the Demographic API, in force on the next request on every replica, where 5.7.0 needed an edit of the configuration file and a restart | `[authz.grants] allowed` in `ferroehr.toml` caps what the CDR may grant, and its default admits `commit_composition` alone; only `admin_role` writes or reads a policy party, and demographic AQL hides one from every other caller; no grant gives `admin_role`: a `hold_roles` grant naming it is refused, and the administrator comes from a token issuer in `role_issuers` or the one Basic user `[authz.rbac] first_admin` names; break-glass is an emergency justification of the versioned access policy, invoked only with a reason that the access record keeps; every policy write is a versioned commit validated against its template and an access record; a federation agreement that breaks a legal check is refused at its commit; a request or a token whose grants cannot be read is refused with `503` | (b), (d), (l) |
| C14 | Someone reads a patient's record as that patient's representative without a representation in force, or a former representative is taken for the patient | high | low: a parent, a guardian or a proxy signs in at a trusted issuer and reads the record the representation names | a representative is admitted only while their `PERSON` holds a live representation of the subject, read from the CDR and never from the token (a `PARTY_RELATIONSHIP` carrying `openehr_access::represents`, within its `time_validity`), and the request is confined to that subject's EHRs; an unrecorded or ended representation is refused with `403` and `refused-representation-unrecorded`; the record's person is only the one whose login binds the `PERSON` the EHR's subject names; the patient writes only a representation of their own record and changes only one they inserted; every access is recorded bound to the representative's `PERSON`, naming the subject and the relationship | (b), (d), (l) |

## Annex I Part I(1): the level of cybersecurity

"Products with digital elements shall be designed, developed and produced in
such a way that they ensure an appropriate level of cybersecurity based on the
risks." The manufacturer applies it through the register above: each risk has
a control, and each control is traced to a point of Part I(2) below. The text
names no measures, so the level is set against the risks of a clinical data
repository holding special-category data, where disclosure cannot be undone
and unavailability is a patient-safety matter.

## Annex I Part I(2), point by point

The chapeau reads: "On the basis of the cybersecurity risk assessment referred
to in Article 13(2) and where applicable, products with digital elements
shall:". Each entry gives the requirement, whether it applies, how FerroEHR
implements it, the evidence, the status (met, partial or gap, describing the
evidence only) and the open work.

### (a) No known exploitable vulnerabilities

"be made available on the market without known exploitable vulnerabilities"

- **Applies:** yes.
- **How:** `cargo deny` fails the build on any RustSec advisory and on yanked
  crates, with each accepted advisory dated and reasoned in `deny.toml`. Each
  of the three images is scanned by Trivy by its pushed digest, on both
  platforms, before it is tagged, so only a passing digest gets a tag, and the
  published images are re-scanned every day. Every shipped binary, in the release
  tarballs and in the images, is built with `cargo auditable`, so it carries
  its Rust dependency list and an image scan sees the crate graph. Every
  release also scans each image and server binary with no severity floor and
  unfixed findings included, joins every finding with its OpenVEX statement,
  and is refused, before any image is tagged, while a finding has none; the
  joined record and the raw reports are release assets. The Rust advisory
  statements are checked against the resolved dependency graph, and an
  operating-system statement that argues from what a binary loads carries
  that linkage as data, which the release lane reads off both Rust binaries
  on both architectures and refuses a contradiction of (#3694).
- **Evidence:** `deny.toml`; `trivy.yaml`; `.github/workflows/scan-and-tag.yml`;
  `.github/workflows/image-scan.yml`; `security/vex/`;
  `scripts/checks/vex-reachability.sh`; `scripts/checks/vex-coverage.sh`;
  `scripts/checks/vex-linkage.sh`;
  `.github/workflows/release.yml` (`vulnerability-record`);
  [the exploitability record](../verifying-releases.md#the-exploitability-record).
- **Status:** partial. Every finding of the full scan carries a judgement or the
  release does not ship, and the scan reads the Rust dependencies of the
  server and viewer binaries from the binaries themselves (#3674, #3675). The
  CRA does not define "known". Four OS findings of the `ferroehr-postgres`
  image are judged `affected` and have no upstream fix: three libxml2
  findings that a database login reaches through PostgreSQL's XML functions,
  which FerroEHR itself never calls (#3673), and the krb5 CVE-2026-107778,
  reached only through a GSSAPI configuration FerroEHR does not ship. Each
  carries an action statement in `security/vex/`. Re-checked on 2026-12-07:
  Debian fixed the other three findings #3708 tracked, CVE-2026-8674 (a long
  resolver search domain) and the glibc JISX0213 findings CVE-2026-77117 and
  CVE-2026-80489, in glibc 2.41-12+deb13u5, which the images of every 6.0.0
  release candidate carry; their remaining statements name the 5.7.0 images
  and the upgrade to 6.0.0. The four stay open, so the status stays partial.
- **Open:** the four `affected` findings (#3708), until Debian ships fixes that a
  rebuild picks up; each such rebuild is a security-only patch with its
  advisory.

### (b) Secure by default, and reset to the original state

"be made available on the market with a secure by default configuration,
unless otherwise agreed between manufacturer and business user in relation to
a tailor-made product with digital elements, including the possibility to
reset the product to its original state"

- **Applies:** yes. The tailor-made carve-out does not: a public release is
  not a tailor-made product agreed with a business user.
- **How:** authentication on, with a boot refusal when no mechanism is
  configured; RBAC on; the admin and management surfaces off; every
  integration off; Swagger UI `private`; the rate limiter on; version signing
  on. Weak settings are refused at boot: an
  `alg: none` token, a symmetric algorithm, a non-HTTPS issuer, an Argon2id
  hash below the floor. The chart runs non-root with a read-only root filesystem,
  all capabilities dropped, `RuntimeDefault` seccomp and an ingress
  NetworkPolicy, and its validation fails a render that loses any of them.
- **Evidence:** `app/ferroehr/assets/ferroehr.default.toml`;
  `app/ferroehr/src/config/auth.rs`; `app/ferroehr/src/config/deployment.rs`;
  `deploy/helm/ferroehr/values.yaml` (`config.deployment.profile`);
  `docker-compose.yml`; `deploy/helm/validate.sh`;
  `scripts/deploy-probes/reset.sh`;
  [the workload](../installation/hardening-workload.md);
  [returning to the original state](../operations-reset.md).
- **Why `sandbox` is the default:** the binary, the chart and the Compose
  files all ship and declare `deployment.profile = "sandbox"`. A `production`
  default would refuse to start until the deployment has separate database
  credentials per domain, a declared subject namespace, a closed audit fail
  mode and a schema-preparation credential of its own, none of which a first
  boot, an evaluation or the quickstart has. An installation that cannot start
  invites accepting every gap by name only to make it start, which records a
  choice nobody made deliberately. A `sandbox` makes no such choice for the
  operator and stays loud instead: it names every open separation on the boot
  banner, in the log and on `/management/status`, and
  `GET /ferroehr/rest/status` reports the profile, so a sandbox cannot pass for
  a production instance. It also means no existing deployment changes
  behaviour by upgrading. The instructions for a deployment holding patient
  data are to set `production`, which refuses every open separation that is
  not accepted by name.
- **Which shipped defaults a production holder keeps:** these are secure as
  shipped and `production` raises nothing about them: authentication on,
  RBAC on, the admin API and every management endpoint off, Swagger UI
  `private`, the rate limiter on, version signing on in `digest` mode with
  read-time verification `strict`, and the audit trail on with the local store and
  no `retention`, which the server refuses at boot where a jurisdiction
  in force sets a ceiling. These must change, and `production` refuses them:
  `authz.rbac.ehr_access_default = "open"`, an
  empty `privacy.subject_namespaces`, one database credential for every
  domain, and `database.migrations = "apply"` on the runtime credential. Three may be
  accepted by name when the deployment closes them outside the server:
  `plaintext_listener`, when a TLS-terminating ingress fronts the port, and
  `shared_cluster`, when one PostgreSQL cluster holds the domains
  in separate schemas under separate roles. The usage report is on by
  default; it carries no health data ([outbound data flows](#outbound-data-flows-annex-i-part-i2g)).
- **Reset:** the book documents returning an instance to its original state,
  configuration and database, for Docker Compose, Kubernetes and a single
  binary. The deployment probe harnesses run the Compose and the Helm
  procedures and read the outcome back: the database volume or the database is
  gone, an EHR written before the reset is not found, the reinstalled server
  migrates the empty database (`P-K8S-RESET-*`), and the Compose server reports
  the shipped configuration (`P-RESET-*`).
- **Status:** partial. The shipped profile is `sandbox`, so a deployment
  holding patient data is secure only after it sets `production` and closes
  the five refused defaults above. The single-binary reset is documented
  and not exercised by a probe; its database step is the one the Helm probe
  runs.
- **Open:** none for the reset.

### (c) Security updates, automatic updates, notification and postponement

"ensure that vulnerabilities can be addressed through security updates,
including, where applicable, through automatic security updates that are
installed within an appropriate timeframe enabled as a default setting, with
a clear and easy-to-use opt-out mechanism, through the notification of
available updates to users, and the option to temporarily postpone them"

- **Applies:** the security-update limb, yes. The automatic-update limb, no:
  see [the justification](#automatic-security-updates-annex-i-part-i2c-and-part-ii7).
  The notification limb, yes: the sentence does not place it under "where
  applicable", and this assessment reads it as applying. Postponement is
  inherent, because the deploying organisation decides when to upgrade.
- **How:** a fix ships in the next tagged release, as a security-only patch
  unless a recorded reason makes that infeasible; there are no backports
  (CRA Art. 13(10)). Users learn of it through the GitHub release, its notes,
  the security advisory and the `### Security` changelog section; the release
  feed (`https://github.com/FerroHEALTH/FerroEHR/releases.atom`) and the
  advisory listing
  (`GET https://api.github.com/repos/FerroHEALTH/FerroEHR/security-advisories`)
  are the subscription route `SECURITY.md` names. The running server states
  the end month of the commitment for its release (five years from the month
  of its release date) on the boot banner, in `ferroehr --version`, on
  `GET /management/info` and on `GET /management/status` as
  `support.status`, and once that month has passed it logs a warning at boot and once a day (Art. 13(19)).
- **No in-product update check.** The server does not contact anyone to learn
  of a newer release. The point names "the notification of available updates
  to users" and is silent on whether the product itself must deliver it.
  FerroEHR has no end-user interface of its own: its users are the deploying
  organisation's operators and the applications that call its API, and an
  update reaches a deployment only through the operators' change control. The
  notice goes to them through the feed and the advisory listing. A check from
  the server would add an outbound connection from every instance holding
  special-category data, would fail wherever the organisation blocks egress
  (as the chart's egress policy lets it), and would reach the operators only
  as a log line.
- **Evidence:** [`SECURITY.md`](https://github.com/FerroHEALTH/FerroEHR/blob/main/SECURITY.md#supported-versions);
  `app/ferroehr/src/support.rs`; `app/ferroehr/src/banner.rs`
  (`banner_states_the_support_period`);
  [how long a version is supported](../upgrades.md#how-long-the-version-you-pinned-is-supported);
  [upgrades](../upgrades.md).
- **Status:** met for the security-update and notification limbs, with the
  notice delivered outside the product as stated above.
- **Open:** none.

### (d) Protection from unauthorised access, and reporting it

"ensure protection from unauthorised access by appropriate control mechanisms,
including but not limited to authentication, identity or access management
systems, and report on possible unauthorised access"

- **Applies:** yes. The list is open ("including but not limited to"); the duty
  is appropriate mechanisms.
- **How:** Basic (Argon2id) and bearer authentication through the
  `ferrohealth-smart` crate: asymmetric signature algorithms only, the
  RFC 9068 profile by default, and each issuer's metadata and keys read at
  boot. Every route carries a SMART on openEHR scope requirement, and a
  `patient/` grant reaches only the EHR of the token's launch context. Then
  RBAC, and the access evaluator over per-EHR `EHR_ACCESS` and the
  controller's access policy. A restricted `EHR_ACCESS` default holds with
  the role gate off, and is refused at boot with authentication off. The
  access evaluator refuses a patient, a SMART patient-context caller, every
  EHR but the one its launch context names, on every route, every EHR an
  Extract names and every row of a query. Every refused access (`401`, `403`) is recorded
  in the access log and counted in the `auth_failures` metric.
- **Evidence:** `app/ferroehr-rest/src/extensions/access/`;
  `app/ferroehr-rest/src/system_log/middleware.rs`;
  `app/ferroehr/src/telemetry/metrics.rs`;
  [authentication](../security.md#authentication),
  [authorization](../security.md#authorization);
  `app/ferroehr/src/config/deployment.rs`
  (`production_refuses_auth_off_unless_accepted_by_name`,
  `production_refuses_rbac_off_and_a_restricted_default_stays_closed`);
  [deployment profile](../installation/configuration.md#deploymentprofile).
- **Status:** met. Reporting is met. `production` refuses
  `auth.enabled = false` at boot unless `auth_off` is accepted by name, and
  `[authz.rbac] enabled = false` unless `rbac_off` is; an accepted gap is
  stated on every boot. The shipped `sandbox` profile accepts both, which (b)
  records.
- **Open:** none beyond (b).

### (e) Confidentiality of stored, transmitted and processed data

"protect the confidentiality of stored, transmitted or otherwise processed
data, personal or other, such as by encrypting relevant data at rest or in
transit by state of the art mechanisms, and by using other technical means"

- **Applies:** yes. The means are a menu ("such as"); application-level
  encryption at rest of the clinical payload is not used, with
  [the justification](#application-level-encryption-at-rest-annex-i-part-i2e).
- **How:** in transit, rustls with TLS 1.3 by default and mutual TLS, or a
  TLS-terminating ingress; integrations offer TLS (syslog over TLS,
  HTTPS-only S3 by default); a renewed server certificate is served without a
  restart, on `SIGHUP` and every `[server.tls] reload_interval`. At rest,
  encryption of the database volumes and backups, which the deploying
  organisation provisions and the go-live checklist requires; national
  identifiers belong in the master patient index, so the CDR holds none. Other
  technical means: three
  pseudonymisation domains on separate credentials, checked by `production`;
  secrets that never render; log sanitising.
- **Evidence:** `[server.tls]` in `ferroehr.default.toml`;
  [B1](../threat-model.md#b1-network-and-protocol),
  [B6](../threat-model.md#b6-the-database),
  [national identifiers stay in the master patient index](../threat-model.md#national-identifiers-stay-in-the-master-patient-index),
  [the go-live checklist](../security/go-live-checklist.md#9-the-database-volumes-and-backups-are-encrypted-at-rest),
  [TLS and database security](../operations.md#tls-and-database-security).
- **Status:** partial. The shipped transport default is plaintext, and
  encryption at rest is the deploying organisation's. `production` refuses a plaintext main
  listener on a routable address unless `plaintext_listener` is accepted by
  name, and a loopback bind is exempt; a deployment behind a TLS-terminating
  ingress accepts the gap by name, because the ingress carries the encryption
  (`app/ferroehr/src/config/deployment.rs`,
  `production_refuses_a_routable_plaintext_listener_and_exempts_loopback`).
  The separate management listener (`management.listen`) binds every interface
  in plain HTTP, so setting it opens the same gap
  (`production_refuses_a_plain_management_listener_on_its_own_port`). The
  syslog audit feed sends over RFC 5425 TLS only, through `ihe-atna`
  (`app/ferroehr/tests/it/system_log_tls_roundtrip.rs`,
  `tls_octet_counted_frame_round_trips`). The change-event outbox sends
  nothing: its readers pull it over the main listener (#4786).
  An enabled audit FHIR feed on an `http://` URL opens `plaintext_audit_feed`,
  and an enabled multimedia store with `an http:// url` opens
  `plaintext_object_store` (#3689,
  `production_refuses_a_plaintext_audit_feed_and_object_store_unless_accepted`).
- **Open:** none.

### (f) Integrity, and reporting corruptions

"protect the integrity of stored, transmitted or otherwise processed data,
personal or other, commands, programs and configuration against any
manipulation or modification not authorised by the user, and report on
corruptions"

- **Applies:** yes, to data, programs and configuration. The configuration
  limb is split with the deploying organisation, with
  [the justification](#configuration-integrity-annex-i-part-i2f).
- **How:** data: immutable versions, each signed (digest or OpenPGP) and
  verified on read in `strict` mode by default; the access log is sealed
  in windows (#6242): about once a minute every committed entry past the
  last window is sealed with the SHA-256 of its entries' ids and content
  digests, each seal following the one before it and signed with the
  keyring's key, and the verifier recomputes every window and every column
  the log derives from an entry's content. The render policy a record's
  FHIR document is rendered under is checked against its digest, and
  `UPDATE`, `DELETE` and `TRUNCATE` on the log are refused by the triggers
  and the runtime role's grants. An entry newer than the last seal (at most
  a minute and the frontier's lag) is protected by those refusals alone. The
  runtime roles read the migration bookkeeping of their schema and cannot
  write it, and the server refuses to start while one can. Programs: SLSA Build L3 provenance and SBOM attestations, cosign on
  the chart, signed tags, immutable releases, a read-only root filesystem.
  Configuration: unknown keys and unknown `FERROEHR__` variables are refused
  at boot.
- **Evidence:** `app/ferroehr/src/versioning/integrity.rs`;
  `app/ferroehr/migrations/audit/0001_baseline_audit_event.sql`;
  `app/ferroehr/migrations/audit/0002_baseline_audit_chain.sql`;
  `app/ferroehr/migrations/audit/0004_baseline_access_log.sql`;
  `app/ferroehr/src/access_log/seal.rs`;
  `app/ferroehr/tests/it/access_log_seal.rs`
  (`a_window_never_covers_an_entry_a_transaction_still_writes`,
  `a_changed_record_in_a_sealed_window_is_reported`,
  `a_removed_record_in_a_sealed_window_is_reported`,
  `an_inserted_record_in_a_sealed_window_is_reported`);
  `app/ferroehr/src/system_log/chain_check.rs`;
  `app/ferroehr/tests/it/audit_chain.rs`
  (`the_chain_check_reports_a_tampered_record_on_the_health_surface`,
  `the_digest_covers_every_column`,
  `every_hashed_column_is_tamper_evident`);
  `app/ferroehr/migrations/clinical/0010_baseline_grants.sql` and its
  party twin;
  `app/ferroehr/src/config/strict.rs`;
  [tamper evidence](../audit-integrity.md#tamper-evidence);
  [verifying releases](../verifying-releases.md).
- **Status:** met. A signature failure on read is refused and logged. The
  server verifies the sealed windows of the system records and the access log one
  minute after boot and then every
  `[audit.store] verify_interval` (default `86400`; `0` turns it off).
  A finding is logged at `ERROR`, counted in `atna_audit_chain_findings` with
  `kind` `damage` or `unverifiable`, and shown by the `audit_chain` indicator
  on `GET /health/readiness` (`DEGRADED` when damaged or
  unverifiable), which never flips readiness. Each replica runs its own check.
  A deployment that sets the interval to `0` reports a corruption only when
  an operator runs `ferroehr audit-chain verify` or `ferroehr access-log verify`.
- **Open:** none.

### (g) Data minimisation

"process only data, personal or other, that are adequate, relevant and limited
to what is necessary in relation to the intended purpose of the product with
digital elements (data minimisation)"

- **Applies:** yes, measured against the [intended purpose](intended-purpose.md).
- **How:** the clinical record carries pseudonymous subject references; the
  data-minimisation pass refuses a party proxy that is the subject; the
  identity, the link and the access log sit in their own domains; telemetry
  carries no identified data; the access-log category classification never
  reaches spans, logs or metrics; `ferroehr report` identifies no person.
- **Evidence:** `app/ferroehr/src/privacy/`;
  `app/ferroehr/src/telemetry/log_sanitize.rs`;
  [privacy and data minimisation](../installation/config-privacy.md);
  [the pseudonymisation boundary](../security.md#the-pseudonymisation-boundary).
- **Status:** met for the processing the intended purpose needs; each outbound
  flow is justified in [the flows table](#outbound-data-flows-annex-i-part-i2g).

### (h) Availability, also after an incident

"protect the availability of essential and basic functions, also after an
incident, including through resilience and mitigation measures against
denial-of-service attacks"

- **Applies:** yes. The measures named are an open list.
- **How:** an admission limit sheds load with `503` and `Retry-After`; per
  principal and per address rate limits, on by default; body limits, header
  read timeouts, HTTP/2 stream caps, statement and query timeouts and a
  result-row cap; panics caught; two replicas, a disruption budget and
  topology spread in the chart; backup and point-in-time recovery documented.
- **Evidence:** `app/ferroehr-rest/src/overload.rs`;
  `app/ferroehr-rest/src/rate_limit.rs`; `app/ferroehr-rest/src/limits.rs`;
  [request limits](../security.md#request-limits-and-rate-limiting);
  [backup and recovery](../database-operations.md#backup-and-point-in-time-recovery).
- **Status:** met. The residual risk is stated in the threat model: an
  authorised caller holding resources is not defended against, and the limiter
  is per process.

### (i) Minimal impact on other devices and networks

"minimise the negative impact by the products themselves or connected devices
on the availability of services provided by other devices or networks"

- **Applies:** yes.
- **How:** every outbound integration is off by default and bounded when on
  (retry limits, batch sizes, poll intervals, connect and request timeouts).
  The usage report sends at most one start report per ten minutes per instance
  and one daily report, each at most 64 KiB. A default-deny egress policy is
  available in the chart.
- **Evidence:** `ferroehr.default.toml`; `deploy/helm/ferroehr/values.yaml`
  (`networkPolicy.egress`); [usage report](../usage-report.md#when-a-report-is-sent).
- **Status:** met.

### (j) Limited attack surface

"be designed, developed and produced to limit attack surfaces, including
external interfaces"

- **Applies:** yes.
- **How:** optional surfaces are off by default (admin, management, SMART,
  multimedia, events, the terminology API); Swagger UI is `private`;
  optional integrations are compiled behind features; the runtime images are
  distroless `nonroot` with no shell; the chart installs an ingress
  NetworkPolicy.
- **Evidence:** `docker/Dockerfile`; `docker/viewer/Dockerfile`;
  [operational surfaces](../security.md#operational-surfaces-what-is-reachable-and-by-whom).
- **Status:** met.

### (k) Exploitation mitigation

"be designed, developed and produced to reduce the impact of an incident using
appropriate exploitation mitigation mechanisms and techniques"

- **Applies:** yes.
- **How:** Rust with `unsafe_code = "forbid"` across the workspace and
  `overflow-checks = true` in release builds; a non-root UID, no shell, a
  read-only root filesystem, all capabilities dropped, `RuntimeDefault`
  seccomp and user namespaces; database credentials split so one leaked DSN
  reaches one domain.
- **Evidence:** `Cargo.toml` (`[workspace.lints.rust]`, `[profile.release]`);
  [the workload](../installation/hardening-workload.md);
  [secrets, detection and response](../installation/hardening-detection-response.md).
- **Status:** met.

### (l) Recording and monitoring, with an opt-out

"provide security related information by recording and monitoring relevant
internal activity, including the access to or modification of data, services
or functions, with an opt-out mechanism for the user"

- **Applies:** yes.
- **How:** the access log records every API access, every record a read or a
  query served, and every refusal, in DICOM PS3.15 and FHIR `AuditEvent`
  form, with syslog and FHIR-feed sinks and ITI-81 retrieval; metrics and
  traces cover the rest. The opt-out is `[audit] enabled`; `production`
  refuses audit off unless accepted by name.
- **Evidence:** `app/ferroehr/src/system_log/`;
  `app/ferroehr-rest/src/system_log/`; [audit trail](../audit.md);
  [observability](../operations.md#observability).
- **Status:** met. A deploying organisation may owe the log under the EHDS or
  national law, so whether it may use the opt-out is outside the CRA.

### (m) Secure removal of all data and settings, and secure transfer

"provide the possibility for users to securely and easily remove on a
permanent basis all data and settings and, where such data can be transferred
to other products or systems, ensure that this is done in a secure manner"

- **Applies:** yes.
- **How:** `ferroehr db erase --confirm <instance>` removes all data and
  settings in one operation: every multimedia blob, then the four schemas with
  every domain, the access log, the stored settings and the instance id. Run
  without `--confirm` it erases nothing and prints what it would remove and the
  value that confirms it. `DELETE {base}/admin/ehr/{ehr_id}` and
  `DELETE {base}/admin/ehr/all` remove single EHRs with every version and
  orphaned multimedia; template and stored-query deletes
  exist as commands. Transfer runs over the authenticated API, over TLS when the
  deployment enables it, and with `ferroehr dump` on the server's machine.
- **Evidence:** `app/ferroehr/src/decommission.rs`;
  `app/ferroehr/tests/it/decommission.rs`;
  [decommissioning](../operations-decommissioning.md);
  [physical deletion](../operations-admin-apis.md#physical-deletion);
  [dump and load](../storage-admin-apis.md#dump-and-load).
- **Status:** met, shipped in #3642. The decommissioning page lists what the
  erase cannot reach and the deploying organisation removes: backups, WAL
  archives and replicas, the chart's Secrets and claims, the database roles,
  configuration files, and the data held by systems the instance sent to.
  Sanitising the physical media is the organisation's. A single party has no
  physical delete over REST, because the openEHR Admin API defines none; the
  page says so and names the alternatives.

## Requirements and limbs that do not apply

CRA Art. 13(4): "Where certain essential cybersecurity requirements are not
applicable to the product with digital elements, the manufacturer shall include
a clear justification to that effect in that technical documentation."

### Automatic security updates (Annex I Part I(2)(c) and Part II(7))

Part I(2)(c) asks for automatic security updates "where applicable", and Part
II(7) for distribution "where applicable for security updates, in an automatic
manner". Neither applies to FerroEHR:

- FerroEHR is a clinical server run under its operator's change control: the
  deploying organisation for a self-hosted instance, Cadasto B.V. for an
  instance it hosts as a service. An upgrade can carry a database migration
  that the operator schedules, backs up for and verifies, so in both cases
  the operator applies an update, never the product by itself.
- A clinical data repository is a system whose unavailability is a
  patient-safety matter (threat model, asset "Availability"). An update the
  manufacturer installs on its own schedule would restart the service and
  migrate the schema at a moment no clinician or operator chose.
- The operator controls the host, the cluster, the image registry it pulls
  from and the network. FerroEHR has no channel of its own into a deployment,
  and adding one would be an inbound path into a system holding
  special-category data, against (j). Where Cadasto B.V. hosts an instance,
  it applies updates as that instance's operator under its own change
  control, not through the product.
- Updates are distributed securely by other means: signed, immutable releases
  with provenance, digest-pinned images, the moving `<major>.<minor>` tags an
  organisation can follow with its own tooling, and the advisory that tells it
  to.

So the automatic-installation limb and the opt-out that goes with it do not
apply, and CRA Annex II point 8(e) (how to turn automatic installation off)
has nothing to describe. The notification limb still applies (#3639).

### Application-level encryption at rest (Annex I Part I(2)(e))

Part I(2)(e) names encryption at rest as one of the means ("such as"). FerroEHR
does not encrypt the clinical payload before it reaches PostgreSQL:

- The payload is stored as canonical openEHR JSON that AQL queries inside;
  encrypting those fields in the application would make them unqueryable,
  which defeats the intended purpose.
- Encryption at rest is provided where the data is stored: at the volume or
  disk layer, for the database volumes and every backup, which the deploying
  organisation provisions and the
  [go-live checklist](../security/go-live-checklist.md#9-the-database-volumes-and-backups-are-encrypted-at-rest)
  requires ([TLS and database security](../operations.md#tls-and-database-security)).
- The identifiers whose disclosure re-identifies a person directly, the
  national identifiers, belong in the master patient index, and the CDR holds
  the subject only as a pseudonym.
- Confidentiality at rest is further carried by "other technical means": the
  separated domains and credentials, and least-privilege roles.

### Configuration integrity (Annex I Part I(2)(f))

Part I(2)(f) lists "configuration" among what must be protected against
modification "not authorised by the user". FerroEHR protects the configuration
it reads: unknown keys and unknown `FERROEHR__` variables stop the boot, secrets
are read from mounted files, and the effective configuration is printed
redacted on demand. It does not sign or checksum its configuration file. The
file lives on the deploying organisation's host or in its Kubernetes secrets
and config maps, under that organisation's access control, and whoever can
change it there is, by the organisation's own decision, a user authorised to
configure the product. Protecting it against other modification is the
platform's job ([secrets, detection and response](../installation/hardening-detection-response.md)).

## Outbound data flows (Annex I Part I(2)(g))

Every connection FerroEHR opens on its own initiative, with what it carries
and why. The database connections are the product's own storage and are not
listed.

| Flow | Default | Carries | Purpose, against the intended purpose |
|---|---|---|---|
| Usage report to `report.ferropulse.eu` | on | instance id, version, commit, specification profile, licence grant type, deployment method, uptime, database health, PostgreSQL major version, CPU and memory ranges, and daily performance aggregates ([fields](../usage-report.md#what-a-report-contains)) | Not part of the clinical purpose: it serves the manufacturer's view of which versions, licence types and deployment sizes run. It carries no health data and no data from a request; the collector refuses an unknown member; the body is at most 64 KiB; `ferroehr usage-report --print` shows it before it is sent; one switch turns it off. Cadasto B.V. decided on 2026-10-06 to keep it on by default and accepts the residual risk, after an adjudication that read ePrivacy Art. 5(3) as requiring prior consent ([privacy notice](../usage-report.md#privacy-notice)) |
| Authorization-server metadata and keys from each `[auth]` issuer | when an issuer is configured | the issuer's well-known URLs; no request data | verifying the tokens the provider's identity provider issues |
| Token introspection (`mode = "introspection"` in an `[[auth.issuer]]` table) | off | each bearer token presented to FerroEHR, with the client credential of `[auth.issuer.introspection.client]` or the token of `[auth.issuer.introspection.bearer]` | asking the issuer whether an opaque access token is active (RFC 7662) |
| Patient identity source over PIXm (`[record] subject_index = "pixm"`) | on (the default provider) | the subject identifier and its assigning authority as ITI-83 specifies, with the client credential of `[pixm.endpoint.credentials.oauth]` when set | resolving a subject to the pseudonym its EHR carries; the source is never asked to resolve a pseudonym back |
| Client-credentials token requests (`[audit.fhir_feed.endpoint.credentials.oauth]`, `[terminology.endpoint.credentials.oauth]`) | off | the product's own client credential and the requested scope; no request data | authenticating the product to the deployment's audit feed and terminology server |
| Terminology server (`[terminology]`) | off | codes and value-set references to validate, expand or subsume | validating terminology bindings on write and expanding `TERMINOLOGY()` in AQL |
| Multimedia to S3 (`[record.multimedia]`) | off | `DV_MULTIMEDIA` bytes above a size threshold, keyed by content hash | storing large attachments of the record outside the database |
| Access log to syslog (`[audit.syslog]`) and to a FHIR feed (`[audit.fhir_feed]`) | off | access records | an off-box copy of the access log, which the threat model asks for |
| Traces and metrics over OTLP (`telemetry.otlp.endpoint`) | off | spans and metrics, with identified data sanitised out | operating the instance |

Each integration except the usage report carries only what its purpose in the
provider's deployment needs, and only to a destination the deploying
organisation configures.

## Annex I Part II: vulnerability handling

Part II binds Cadasto B.V. These are processes, carried out partly through the
repository's tooling; none is a property of the software a deployment runs.
The manufacturer's policy is the same for every FerroHEALTH product and is
published in the FerroHEALTH book
([security](https://ferrohealth.eu/docs/security.html),
[post-market](https://ferrohealth.eu/docs/post-market.html)); the steps bound
to FerroEHR's repository are `docs/post-market.md`.

| Point | How the manufacturer applies it | Status | Tracker |
|---|---|---|---|
| (1) Identify components; SBOM | an SBOM per published artefact: CycloneDX of the cargo graph per binary, SPDX per image, SPDX of the repository, CycloneDX per `openehr-*` crate attested against its `.crate` archive, and CycloneDX per chart version naming its images by digest, explained in [the SBOMs](../verifying-releases.md#the-sboms-one-per-published-artefact); vulnerabilities in VEX, `deny.toml`, the changelog and each release's exploitability record | met | shipped, #3643 |
| (2) Remediate without delay; security updates apart from functionality | acknowledgement within about 5 and assessment within about 10 business days; a fixed release within 7, 30 or 90 days of the confirmed assessment for a Critical, High or Medium vulnerability and with the next release for a Low one; a fix ships as a security-only patch unless the release notes record why that is infeasible (the FerroHEALTH security policy, linked from `SECURITY.md`) | met as policy from this change on | shipped, #3644 |
| (3) Regular security tests and reviews | daily fuzzing of seven parsers, CodeQL, OpenSSF Scorecard, clippy with the reliability lints, `cargo deny`, image scans, conformance runs, the deploy probe | met | none |
| (4) Disclose fixed vulnerabilities | a GitHub security advisory for every fixed vulnerability, with CVSS, affected and fixed versions and remediation, and the criteria for a delay (the FerroHEALTH security policy, `SECURITY.md`, `docs/post-market.md`); each advisory is published with the fixing release, in the repository's [security advisories](https://github.com/FerroHEALTH/FerroEHR/security/advisories) | met | shipped, #3645 |
| (5) Coordinated vulnerability disclosure | the FerroHEALTH security policy, with FerroEHR's reporting routes and scope in `SECURITY.md` and `security.txt` | met | none |
| (6) Share vulnerability information; a contact address | GitHub private reporting and `security@cadasto.com`; component vulnerabilities reported upstream and recorded in a register | met as policy from this change on | shipped, #3646, #3648 |
| (7) Distribute updates securely | provenance, attestations, signed tags, immutable releases, digest-pinned and scanned images, crates.io Trusted Publishing; the automatic limb does not apply ([above](#automatic-security-updates-annex-i-part-i2c-and-part-ii7)) | met | none |
| (8) Disseminate updates without delay, free of charge, with advisories | public, immutable releases and moving tags; advisories under (4); whether "free of charge" holds for every commercial licence is a point for counsel | partial | shipped, #3645; counsel's answer open, #3647 |

## Security-relevant paths

These are the paths of the repository that hold an asset or a control of the
register above. A release that changes any of them since the previous release
is refused unless this page gains a row in its Revisions table:
`scripts/checks/cra-risk-assessment.sh --since <previous tag>` runs in the
release lane, and the same script refuses a declared path that no longer
exists, so the list cannot rot. CRA Art. 13(14) asks for procedures that keep
each product of a series in conformity as its design changes.

<!-- security-relevant-paths:start -->
- `app/ferroehr-rest/src/extensions/access` authentication, the RBAC gate, the access evaluator's request seam and the enforcement point
- `app/ferroehr-rest/src/smart` SMART scope enforcement
- `app/ferroehr/src/config/auth.rs` the authentication configuration
- `app/ferroehr/src/config/authz.rs` the authorization configuration
- `app/ferroehr/src/config/deployment.rs` the deployment profiles and their refusals
- `app/ferroehr/src/system_log` the access log and the audit chain
- `app/ferroehr-rest/src/system_log` the audit middleware
- `app/ferroehr/migrations/audit` the audit store
- `app/ferroehr/src/versioning/signature` version signing
- `app/ferroehr/src/versioning/integrity.rs` the integrity check of stored versions
- `app/ferroehr/src/privacy` the pseudonymisation boundary
- `app/ferroehr/src/decommission.rs` the erase of all data and settings
- `docker/Dockerfile` the server image
- `docker/viewer/Dockerfile` the viewer image
- `docker/postgres/Dockerfile` the database image
- `deploy/helm/ferroehr/templates` the chart's security contexts and policies
- `deploy/helm/ferroehr/values.yaml` the chart's shipped defaults
<!-- security-relevant-paths:end -->

## Revisions

CRA Art. 13(3) has the assessment "updated as appropriate during a support
period", and Art. 13(7) has the manufacturer update it "where applicable" as
vulnerabilities and third-party information arrive. It is revised:

- with every release whose changes touch an asset or a control in the register
  (the [security-relevant paths](#security-relevant-paths), gated at release,
  #3649);
- when a vulnerability or an incident shows a risk the register does not name;
- when the [intended purpose](intended-purpose.md) changes.

| Version | Date | Change |
|---|---|---|
| 1 | 2026-10-06 | First assessment, from the CRA Annex I audit of #3611 |
| 2 | 2026-10-07 | (a): the per-release exploitability record (#3636), the viewer image scanned before it is tagged (#3674) and every release binary and image binary built with `cargo auditable` (#3675); (b): the declared profile in the chart and the Compose files, the reasons for `sandbox` and the shipped defaults a production holder keeps, and the reset procedure (#3637); Part II(1): SBOMs for the crates and the chart (#3643); the declared security-relevant paths and their release gate (#3649); (m): the erase command and the decommissioning page (#3642); (e): a plaintext `amqp://` broker refused under `production` (#3676); (e): a plain `http://` audit FHIR feed and a multimedia store with `an http:// url` refused under `production` (#3689); (b): the Helm reset run by the Kubernetes probe harness (#3677) |
| 3 | 2026-10-08 | Part II: the manufacturer's vulnerability-handling and post-market policy is cited from the FerroHEALTH book, where it moved for every FerroHEALTH product; the measures are unchanged (#3701) |
| 4 | 2026-10-08 | Reviewed for release 4.3.6 against the security-relevant paths changed since 4.3.5: the outbound FHIR emitter and its AMQP flow are gone with the in-tree connector (#3080), so the outbound-flow table names change events alone on AMQP; (a): the `ferroehr-postgres` image drops GnuPG and `gosu`, and every operating-system finding of the three images carries an OpenVEX judgement in `security/vex/` (#3673) |
| 5 | 2026-10-15 | Reviewed for release 4.3.9 against the security-relevant paths changed since 4.3.6. (d): the ABAC patient scope covers queries that read only the EHR row and every query plan, the direct routes refuse a subject-less or ambiguous EHR to a patient caller, and `[authz.abac] patient_namespace` names the claim's namespace (#3771); `ehr_access_default = "restricted"` holds with the role gate off, is refused at boot with authentication off, and the role gate off is the `rbac_off` gap `production` refuses (#3742); the viewer's Basic sign-in follows only a same-origin `next`. (e): protected national identifiers sealed per party version inside the commit, write responses serving the sealed form, plaintext protected values refused on import and admin load (#3772); the server certificate re-read every `reload_interval_secs` and EC keys in SEC1 or PKCS#8 (#3765, #3761); the OIDC `503` and a JWK Set parse error no longer quote the provider's URLs or key material (#3666); the CDR and the viewer verify an identity provider against the platform trust store (#3767). (f): digest version 2 of the audit chain over every column (#3686); the runtime roles read-only on the migration bookkeeping, checked at boot in every database a pool reaches; version-signing errors carry their cause once (#3684). (a): rustls 0.23.46 for RUSTSEC-2026-0346 to -0349, and the release lane checks the linkage the OS VEX statements rest on (#3694); the seven `affected` findings of #3708 are unchanged. The chart: in-chart clients follow the server's TLS (#3714), FerroBRIDGE as an opt-in, cluster-internal workload (#3713), `client_auth: required` refused at render (#3760), an Ingress in front of a TLS listener sending TLS to it (#3766), and the migration Job under its own hook ServiceAccount. No risk added to the register |
| 6 | 2026-10-19 | Reviewed for release 5.0.0 against the security-relevant paths changed since 4.3.11: in `app/ferroehr/src/privacy/detect.rs` the Finnish personal identity code rule cites Valtioneuvoston asetus väestötietojärjestelmästä 128/2010, 2 §, in place of the agency's web page (#3840); the detection and its control-character table are unchanged. No risk added to the register |
| 7 | 2026-10-20 | Reviewed for release 5.1.0 against the security-relevant paths changed since 5.0.0. (d): authentication and the SMART on openEHR scope check move onto the shared `ferrohealth-smart` crate (#3872): only asymmetric algorithms verify a token, so the HMAC key is gone, every route carries a scope requirement, and a `patient/` grant is confined to the launch context's EHR, with the route parameter read from the full request path. The audit FHIR feed and the remote policy service authenticate with an OAuth 2.0 client-credentials token, and a policy service that cannot be reached with one fails the request closed (#3829), so the outbound-flow table names the token requests and the issuer metadata read at boot. (e): the chart mounts a database CA for `sslmode=verify-full` (`database.caConfigMap`), which the Kubernetes probe observed against four TLS clusters (#3788); a rotated mTLS client CA is re-read without a restart (#3769). No risk added to the register |
| 8 | 2026-10-20 | Reviewed for release 5.2.0 against the security-relevant paths changed since 5.1.0. (d): authentication moves to `ferrohealth-smart` 0.3.1 (#3875): the crate now caches verified Basic credentials under a keyed hash (`[auth.basic] cache_ttl_seconds`, default off), refuses a bearer value outside the RFC 6750 §2.1 `b64token` syntax as `invalid_token`, and refuses a blank `sub`, each of which FerroEHR held itself before; `[auth] scopeless_subjects` is honoured under the SMART on openEHR requirement. The EHDS Art. 8 restriction of access hides restricted data from every professional route, query and export, with an emergency override by a configured role and a declared emergency purpose (#3682). (e): a party's protected national identifiers are read back only through an admin route that also needs `authz.rbac.identifier_reader_role`, and every read is an access record (#3776); an EHR extract never carries a sealed identifier between deployments (#3777). No risk added to the register |
| 9 | 2026-10-22 | Reviewed for release 5.3.0 against the security-relevant paths changed since 5.2.0. (l): the access log is written through FerroAUDIT's `ehds-logging` and `ihe-atna` 0.2.4 (#3887, #3902): the record carries the token's issuer, client and `jti`, the ITS-REST operation id and the outcome again, names each category by its HL7 Europe `<system>\|<code>` token and says what the classification was read from (audit migration 0012); the syslog feed sends over RFC 5425 TLS only, so the UDP transport and its `audit_syslog_udp` deployment gap are gone. (d): authentication moves to `ferrohealth-smart` 0.4.0, and a Basic request the verified-credential cache admits writes no login record (#3895); the SMART launch route reads `ehr_id` with the one form decoder every query parameter now uses (#3891). (a): `rustls-webpki` 0.103.16 and the webpki roots 1.0.10 for RUSTSEC-2026-0381 to -0383 (GHSA-pmpg-vfwr-99qv). Both images build on Rust 1.99.1 with the builder digest re-resolved; the other paths changed only in tests. No risk added to the register |
| 10 | 2026-10-22 | Reviewed for release 5.3.2 against the security-relevant paths changed since 5.3.0; the v5.3.0 and v5.3.1 tags exist but their releases never published, so 5.3.2 is the first release since 5.2.0 and revision 9 covers the rest of its changes. (a): the distroless runtime base of both images is re-resolved to `ca-certificates` 20250419+deb13u1 for DSA-6572-1 (#3926, GHSA-pmpg-vfwr-99qv), the only package that differs from the previous base, which removes the compromised eMudhra (emSign) intermediates from the system trust store. No risk added to the register |
| 11 | 2026-10-24 | Reviewed for release 5.4.0 against the security-relevant paths changed since 5.3.3. (f): in `[record.signing] mode = "pgp"` an ECDSA or Ed448 signing key is refused at boot, so the constant-time defect of RUSTSEC-2026-0387 in `crypto-bigint` 0.5.5 is reached only over public keys and signatures, in verification (#3965, `security/vex/rust-advisories.openvex.json`); the signer takes the newest subkey that may sign, never a revoked or expired one, the primary key only when its self-signature grants signing, and no subkey while the primary key is revoked or expired (RFC 9580 §5.2.3.10, §5.2.3.13; #3967, #3969, #3971). (l): the audit drain closes its syslog connection with a TLS `close_notify` when it exits, so the records it sent last are not lost (#3959, `ihe-atna` 0.2.5). (a): the viewer image build no longer downloads the Tailwind standalone binary, one fewer third-party build input (#3932). No risk added to the register |
| 12 | 2026-10-24 | Reviewed for release 5.4.1 against the security-relevant paths changed since 5.4.0. (d): under SMART an authenticated request for a method the route does not serve is answered `405` with `Allow` before the scope check, and a request without a credential is still `401`, so the scope check runs only on served methods (#3987). (e): the CDR asks one terminology server under `[terminology]` with one client credential, mounted by the chart as `secrets.terminologyClientSecret`; its token endpoint URL is masked in every rendering of the grant; terminology inputs travel in a `POST` body, so a code no longer appears in a URL; the per-server mutual-TLS certificates and pinned trust bundles are removed, and the server is verified against the platform trust store (#3085). The chart's NetworkPolicy wording follows the renamed key without a rule change. No risk added to the register |
| 13 | 2026-10-25 | Reviewed for release 5.4.2 against the security-relevant paths changed since 5.4.1. (f): in `[record.signing] mode = "pgp"` a valid Certification Revocation of a Direct Key signature, created at or after it, cancels that signature, so neither its signing flag nor its key expiration lets the primary key sign (RFC 9580 §5.2.1.13, §5.2.3.10; #3972). (l): an access record whose patient lookup failed says `unavailable` instead of `not-found`, so a search by the patient's identifier can tell a failed lookup from an EHR without a subject (Regulation (EU) 2025/327 Art 9(1); #3900); `ihe-atna` 0.2.7 answers the syslog connection's liveness probe without a timer tick, which removes a millisecond wait per record from the audit drain (#3954). (d): `ferrohealth-smart` 0.5.0 refuses authorization-server metadata that repeats a member name (RFC 8259 §4; #4002). (a): `utoipa-swagger-ui` 10.0.2 takes the yanked zip 8.6.0 and its three extraction advisories out of the build (#3799; GHSA-vv5m-jxxh-4627, GHSA-4v9h-p7m9-rh26, GHSA-4684-h2q9-2vcp). No risk added to the register |
| 14 | 2026-10-27 | Reviewed for release 5.5.0 against the security-relevant paths changed since 5.4.2. (a): the zstd bindings move to zstd 0.14.3, zstd-safe 8.2.0 and zstd-sys 2.1.2, past four RUSTSEC advisories that response compression and decompression reach (#4095, GHSA-cwhv-87pq-3c3c); `ferrohealth-smart` 0.7.1 masks the userinfo of a grant-table URL no parser accepts (#4038, GHSA-vphj-3f8c-5hpx); the PostgreSQL image base is re-pinned to the 2026-10-21 respin of 18.6 (#4084). (d): opaque access tokens are checked by token introspection under `[auth] mode = "introspection"` (#4033); `[auth] ca_file` trusts a private issuer CA on every platform, with its chart value (#3909); the issuer metadata file is read through the shared parse (#4165); the caller's roles come from `ferrohealth-smart` and the policy decision from `ferrohealth-authz`, with `[authz.rbac] user_role` retired (#4028, #4038); Basic credentials are cached for 300 seconds by default (#4088); a cohort query and an AQL query rooted at a demographic class apply the population gate (#4247). (g): the EHR index asks an IHE patient identity source over PIXm by default and a server without one refuses to start unless `[pixm] subject_index = "local"` is set, so subject identifiers leave the instance only to the source the deployment names (#3380, #4242); both new flows are in the outbound data flows table, and the chart's `usageReport.enabled=false` now reaches FerroTERM, FerroBRIDGE and FerroPIX (#4270). (j): the server and the viewer run on the family HTTP stack of `ferrohealth-server` (#4137, #4139), the server reads only the configuration file it is named (#4087), and Template Data Document import and its routes are removed (#4199). (l): the audit trail takes a forwarded client address only from a `[server] trusted_proxies` peer (#4025); syslog frames are delivered from `ihe-atna`'s spool with retries (#4029); the ITI-81 retrieval is read and answered by `ihe-atna` and requires a `date` (#4030, #4040); the access record carries the data permit (#3379, #4120) and every access to one EHR names the EHR and the user (#4192); the chain check verifies from the last intact link (#4100, #4102). (m): each access record is deleted at its own retention end (#3899). No risk added to the register |
| 15 | 2026-10-28 | Reviewed for release candidate 5.6.0-rc1 against the security-relevant paths changed since 5.5.0. (h): `ferrohealth-server` 0.3.7 closes a plain-HTTP connection that sends no request header within `[server] header_read_timeout_ms`, counted from accept, and pauses accepting for up to a second after `EMFILE` or `ENFILE`, so silent connections from a client with no credentials no longer exhaust the file descriptors (#4283, GHSA-2mc2-h3jq-c5wg). (d): the patient-data gate and the SMART route table judge a route by the namespace it is served under, ITS-REST under `/openehr/v1/`, FHIR and IHE under `/fhir/r4/` and the extensions under `/extensions/v1/`, so every moved route keeps its gate and its scope (#4330). (f), (l): the audit store renders each record's `AuditEvent` from its columns under the render policy the record names, the chain digest covers every column, the search tokens included, in one version, each render policy and search token is checked against its digest, and audit migration 0017 refuses a store holding records of an earlier release (#4300, #4302, #4313); a deployment that declares no category map classifies through the map FerroEHR ships, and the production profile refuses one with no map at all as the `no_category_map` gap (#4298). (a): the server and viewer images build on the refreshed `gcr.io/distroless/cc-debian13:nonroot` digest. No risk added to the register |
| 16 | 2026-10-29 | Reviewed for release candidate 5.6.0-rc2 against the security-relevant paths changed since 5.5.0, after revision 15 reviewed 5.6.0-rc1, which was tagged and not published. (d): the ABAC request carries `category` and `origin` resource attributes on composition, contribution and query operations, which the Cedar schema declares and a remote PDP binding may name (#4299). (l): a body without `FEEDER_AUDIT` committed directly by a client the `[[authz.origin]]` register names records that client's origin instead of the server's `system_id` (#4299). (m): a retention period may be keyed on a registered origin, and the due list lists such a period over the objects of that origin (#4299). (b): the Helm chart has no default deployment profile and refuses to render until `config.deployment.profile` names `sandbox` or `production`, so an installation no longer runs the sandbox posture by omission (#4294). (d): a `[server.tls]` table that sets `client_ca_file` under `client_auth = "none"` is refused at load on `ferrohealth-server` 0.3.9, since such a listener asks no client certificate (#4349, GHSA-52mf-qg39-4q4j). (l): the FHIR rendering of an unclassified access record carries the BALP `entity:data` slice (#4353). No risk added to the register |
| 17 | 2026-10-29 | Reviewed for release candidate 5.6.0-rc3 against the security-relevant paths changed since 5.6.0-rc2. (d): the authentication layer, the ABAC enforcement point and the EHR access gate answer their `401` and `403` as RFC 9457 problem details, and under the FHIR base as an `OperationOutcome`, with the same status and the same decision as before; the refusal names the request id as its `instance` (#4342). (l): FerroEHR takes `ehds-logging` and `ihe-atna` 0.3.2, and the FHIR `AuditEvent` names the object an access touched by its openEHR object id as `entity.what.identifier` (#4366); the audit store writes a drained batch, its search tokens and its token sets in one transaction, and the GIN index on `search_tokens` collects new entries in a 512 kB fast-update list (GIN `fastupdate`), set by audit migration 0019 with 0017 kept at its 5.6.0-rc2 text, so the chain and its digests are unchanged and an audit store that 5.6.0-rc2 migrated upgrades in place (#4375, #4424); the fail-closed `503` of the audit middleware is problem details (#4342). (h): `ferrohealth-server` 0.4.0 closes a kept-alive connection idle for `[server] idle_timeout_ms` (120000 by default), and `[server] header_read_timeout_ms` counts from the first byte of each later request head, so a silent connection is still closed after accept by the head bound and an idle one by the idle bound (#4417). (b): the chart runs FerroPIX 0.0.12 by digest with its chart 0.3.4, whose pods run without service links and in a user namespace by default (#4392). No risk added to the register |
| 18 | 2026-10-31 | Reviewed for release candidate 5.6.0-rc4 against the security-relevant paths changed since 5.6.0-rc3. (d): with `[authz.rbac] enabled`, a bearer token whose SMART on openEHR resource scopes are all `system/` scopes passes the role gate on clinical operations, and its scopes then decide what it reaches through the SMART check that runs after the role gate; a `user/` or `patient/` token, a token with no SMART on openEHR scope and a Basic user still need a role, and an admin operation still needs the admin role (#4467). (j), (a): the viewer image ships one server binary with FerroUI's stylesheet, theme and scripts compiled into it, with no `/site` tree, no WebAssembly and no `cargo-leptos` build tool, and its Content-Security-Policy is `script-src 'self'; style-src 'self'` with no nonce and no `'wasm-unsafe-eval'` (#4433). (d): clinical migration 0026 and party migration 0018 grant `MAINTAIN` on the partitioned `node`, `version` and `vo_attestation`, and on `clinical.ehr`, to `ferroehr_clinical` and `ferroehr_party`, which adds `ANALYZE`, `VACUUM`, `CLUSTER`, `REINDEX` and `LOCK TABLE` on tables those roles already write, and the threat model's grant table names it (#4453). No risk added to the register |
| 19 | 2026-10-31 | Reviewed for release candidate 5.6.0-rc5 against the security-relevant paths changed since 5.6.0-rc4, which was tagged and not published: none of the declared paths changed. (a): the 5.6.0-rc4 vulnerability record stopped the release on CVE-2026-84243, the glibc gettext `LANGUAGE` directory traversal, which has no Debian fix for trixie; it is judged `not_affected` in the three images, since the `ferroehr` and `ferroehr-viewer` programs never leave the C locale and in `ferroehr-postgres` only the operator's container environment can set `LANGUAGE` (#4500, `security/vex/ferroehr-os.openvex.json`, `security/vex/postgres-os.openvex.json`). The viewer takes its Content-Security-Policy from `ferrohealth-server` 0.4.2 with the policy unchanged (#4439). No risk added to the register |
| 20 | 2026-11-01 | Reviewed for release candidate 5.6.0-rc6 against the security-relevant paths changed since 5.6.0-rc5. (d): FerroEHR takes `ferrohealth-smart` 0.8.7, which decides whether a request may be the person's own (a SMART `patient/` grant or the ABAC patient claim, also beside `user/` or `system/` grants); with the EHDS Art. 3(3) delay turned on (`[privacy.access_delay]`, off by default), such a request reads a held COMPOSITION as an unknown one (`404`) and a query, an export and a CONTRIBUTION leave it out, the treating professional releases it from a clinical route with the checks of a write to that EHR, which refuses a request that may be the person's, and the hold register (placing a hold by hand, reading it, the controller's release) is served under `/admin/access-delay` (#4351, clinical migration 0027, party migration 0019). (d): a write under a token whose SMART resource scopes are all `patient/` scopes records `PARTY_SELF` as committer whatever the request names, and its update or deletion of a version a professional committed is refused with `403`, directly or inside a CONTRIBUTION; a service `auth_failure` answers `403` where it answered `500` (#4350). (l): `ehds-logging` and `ihe-atna` 0.3.3; the person's subject-scoped ITI-81 read leaves out the records about a held composition until release or expiry, while the syslog and FHIR feeds and the event stream carry them as controller feeds (#4351, #4521); placing, releasing and expiry of a hold are access records; ITI-81 finds a request id or a created version uid from the record's own columns, and retention deletes the search tokens no remaining record names while the database refuses to delete one a kept record names (audit migration 0020, #4524). The Service Model vocabulary leaves identifiers and comments on these paths with no change of behaviour (#4213). No risk added to the register |
| 21 | 2026-11-01 | Reviewed for release candidate 5.6.0-rc7 against the security-relevant paths changed since 5.6.0-rc6. (d): the EHDS Art. 10 opt-out, off until `[authz.rbac] access_service_roles` declares the access-service roles: while an EHR carries it, a caller holding such a role reads the EHR as absent at every route, query and export, and every other caller reads it as before; an access-service caller that declares one of `[audit] emergency_purpose_codes` and does not act for the person reads it under the Art. 10(2) override, with the emergency mark on its access record; the controller records, reverses and reads the register under `/admin/access-opt-out`, and recording is refused with `400` while no access-service role is declared (#4516, clinical migration 0029). (d): every write checks its committer against the authenticated caller, so a committer naming another login of the caller's token issuer or of this server, or a `PARTY_SELF` committer from a caller who is not the record's person, is refused with `403`, and a Bearer caller's default committer is issued by the token issuer (#4520, #4585). (f): a CONTRIBUTION's merge inputs (`other_input_version_uids`) are signed with the version they belong to (#4577). (l): the syslog form of an EHR-level access record names its object beside the patient, so the record of an Art. 3(3) hold names the held composition (#4569); recording, reversing and reading the opt-out register are access records, and an override read on a route that names the EHR adds an `access-opt-out-override` record against it (#4516). No risk added to the register |
| 22 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc8 against the security-relevant paths changed since 5.6.0-rc7. (d): the role gate, the SMART on openEHR check and the access classification read one operation table for each operation's permission letter, composition gate and audit class, and no operation's requirement changed (#4721); the read-only ADL 1.4 to ADL 2 conversion of a stored template carries the SMART on openEHR `template` read requirement of the released template reads, and that of a stored archetype the requirement of the archetype routes (#4655); a `POST`, `PUT` or `DELETE` on a COMPOSITION refused under a GDPR Art. 18 restriction answers `403` with the `processing-restricted` problem type a restricted read carries, and the access layer's refusals take the one service error type with their statuses unchanged (#4657). (d), (j): the empty linkage domain is gone with its `ferroehr_linkage` role, its pool, its `[storage.linkage]` and `[storage.migrate.linkage]` tables and the chart's `database.linkage` and `backup.linkage` values and backup CronJob; audit migration 0021 drops the schema, revokes the role's grants on `ext`, drops the role once nothing in the cluster names it and drops `btree_gist`, and the deployment posture measures three domains; a cohort and the AQL demographic join resolve a subject through the `ehr` subject columns and still write their `linkage`-domain access records (#4675, #4684). (d): ext migration 0009 grants the clinical role `SELECT` on `ext.posture`, which the subject pseudonym guard reads under a separated clinical credential (#4675). (d): every item-tag operation is checked by ABAC in the mode of its target, so a patient-scoped or template-scoped rule refuses a tag read or write wherever it refuses the target's read or write, and a COMPOSITION tag read falls under the `EHR_ACCESS` privacy ceiling (#4768). (e), (g): the identifier scan reads a `DV_IDENTIFIER`'s declared `type`: one that declares an item is not refused, one in a `FEEDER_AUDIT` is scanned only when its `type` names a person identifier, and free text and untyped identifiers are scanned as before (#4702). (l): the conversion routes are access records, the template conversion naming the template it reads (#4655); a COMPOSITION tag read's access record names the tagged COMPOSITION (#4768); under `deployment.spec_profile = "stable"` a party read records one access to each party it discloses through `reverse_relationships` (#4775); the audit store's batch insert takes one batch-column struct (#4747); functions no path called are deleted from the audit store, the chain check and the signing key with no change of behaviour (#4746). No risk added to the register |
| 23 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc9 against the security-relevant paths changed since 5.6.0-rc8, which was tagged and not published. (a): the 5.6.0-rc8 vulnerability record stopped the release on findings that had no judgement; the three gcc-14 libstdc++ findings CVE-2026-114690, CVE-2026-114691 and CVE-2026-115455 are judged `not_affected` in the three images, since each fix changes only a header template, the `ferroehr` and `ferroehr-viewer` programs contain no C++ code and PostgreSQL does not link libstdc++, and the ten SQLite findings CVE-2026-119371 to CVE-2026-119379 and CVE-2026-119591 are judged `not_affected` in `ferroehr-postgres`, where only `lslogins` reaches SQLite and nothing runs it (#4789, `security/vex/ferroehr-os.openvex.json`, `security/vex/postgres-os.openvex.json`); the vulnerability record now also runs on a release pull request and every day, so such a finding refuses before the tag (#4795). (f), (l): audit migration 0022 drops `audit.reap_audit_events`, `audit.reap_audit_events_years` and `audit.reap_audit_events_before` with their `EXECUTE` grants, and the unused store method that called `audit.reap_audit_events` is deleted; the trail is reaped only through `audit.reap_audit_events_due`, which honours each record's own retention end, as before (#4770). No risk added to the register |
| 24 | 2026-11-02 | Reviewed for release candidate 5.6.0-rc10 against the security-relevant paths changed since 5.6.0-rc9, which was tagged and not published. (d): the outbox feed, `GET /admin/outbox/{reader}` and `POST /admin/outbox/{reader}/ack`, needs the `__ferroehr.outbox` scope alone: the product scope does not reach it, the outbox scope reaches no other admin route, and under `[authz.rbac]` the admin role is needed as on every `/admin` route; it serves the PHI-free envelopes after the reader's cursor to the readers `[record.change_feed] readers` names, and leaves out an EHR under a restriction, an EHDS Art. 8 access restriction or an unoverridden research objection at read time (#4786, #4766). (j), (e): FerroEHR no longer publishes to a message broker, so the AMQP publisher and its `lapin` dependency, `[events]`, the `/admin/event_subscription` routes and their store, the `plaintext_broker` deployment gap and the chart's `secrets.eventsUrl` and `config.events` are gone, and the outbox sends nothing: its readers pull it over the main listener (#4786). (l): every feed read is an access record (#4786). (d): the ABAC enforcement point and the EHR access gate read a body through the negotiation module's decoder at its new path, with no decision changed (#4722). No risk added to the register |
| 25 | 2026-11-04 | Reviewed for release 5.6.0 against the security-relevant paths changed since 5.6.0-rc10. (d): an EHR whose `ferroehr.access_control.v1` settings do not parse is held closed, where it was served at the default level; a CONTRIBUTION, an EHR Extract import or an archive load that carries such settings is refused with `400`; and an administrator repairs a held EHR with `POST /admin/ehr-access/repair` (#4846, #4854, #4865, #4853). (d): `POST /message/export` checks the `EHR_ACCESS` settings of every EHR its manifest names before it reads any content (#4864), both EHR Extract export routes and both import routes pass the ABAC pre-check (#4869, #4872), and a privacy override whose `uid` names neither a `VERSIONED_COMPOSITION` nor one of its versions is refused with `400` (#4837). (l): an export under the Art. 10(2) override records the override against each EHR it exports (#4870). (d): the viewer signs in and keeps its session through `ferrohealth-session`, with an absolute session lifetime and the session watch (#4873, #3057, #4223), and refuses a CDR request whose URL would leave the configured CDR (#4954). (a), (e): the PostgreSQL image builds on the 2026-11-02 respin of `postgres:18.6` (#4836) and the base images take a digest update; the chart pins FerroTERM 0.4.1, FerroPIX 0.0.15 and FerroBRIDGE 0.0.19 by index digest, and its FerroBRIDGE needs `[auth]` for a mapping set (#4933, #4981); the family crates move to their newest releases, and `[telemetry.otlp]` refuses its TLS files beside an endpoint that is not `https://` (#4968). No risk added to the register |
| 26 | 2026-11-05 | Reviewed for release 5.6.1 against the security-relevant paths changed since 5.6.0. (a): the chart deploys FerroPIX 0.0.16 with its chart 0.3.8 and FerroBRIDGE 0.0.20, each pinned by its index digest, and the hosted database box ferroehr-postgres 5.6.0; the published-image scan of 5.6.0 found no fixable HIGH or CRITICAL finding and no finding without a judgement (#4987, #4892, #4893). (b): the shipped defaults in `values.yaml` and `_helpers.tpl` change only in these image references; no key, profile or policy changes, and FerroPIX 0.0.16 and FerroBRIDGE 0.0.20 rename or remove no configuration key the chart sets (#4987). The server and viewer take `ferrohealth-config` 0.2.9, `ferrohealth-server` 0.4.4, `ferrohealth-telemetry` 0.2.5 and `ferrohealth-usage-report` 0.2.1, whose releases change no public API or behaviour (#4987). No risk added to the register |
| 27 | 2026-11-05 | Reviewed for release 5.6.2 against the security-relevant paths changed since 5.6.1, which was tagged and not published: none of the declared paths changed. (a): the 5.6.1 vulnerability record stopped the release on CVE-2026-76844, a heap overflow in zlib's gzip file writer after a failed write, which has no Debian fix for trixie; it is judged `not_affected` in the three images, since the `ferroehr` and `ferroehr-viewer` programs never load the Debian zlib and in `ferroehr-postgres` the zlib 1.3.1 overflow needs a `gzclearerr()` call that nothing in the image imports (#4993, `security/vex/ferroehr-os.openvex.json`, `security/vex/postgres-os.openvex.json`). The published 5.6.0 images carry the same zlib package, and the same statements judge the finding there. No risk added to the register |
| 28 | 2026-11-05 | Reviewed for release 5.6.3 against the security-relevant paths changed since 5.6.2, which was tagged and not published. (a): the 5.6.2 release stopped at the performance guard, whose baseline was the unpublished v5.6.1; the guard now compares against the newest published release, so a release is still measured against the images users run (#4998). RUSTSEC-2026-0440 (`astral-tokio-tar` unmaintained) is judged `not_affected`, since only the test harness reaches the crate and no shipped artefact contains it (#4996, `security/vex/rust-advisories.openvex.json`). The server and the viewer take `ferrohealth-server` 0.5.0, which removes forwarding functions and changes no behaviour (#5000). (b): the shipped defaults in `values.yaml` and `_helpers.tpl` change only in the FerroBRIDGE image reference, 0.0.21 pinned by its index digest, which renames or removes no configuration key the chart sets (#5017). No risk added to the register |
| 29 | 2026-11-10 | Reviewed for release candidate 5.7.0-rc1 against the security-relevant paths changed since 5.6.3. (d): every person is bound to a demographic `PERSON`: a login no party carries is refused with `403` and `refused-unbound`, with no login-only committer, and a bound caller commits under the committer the server derives from its party (#5003, #5004, #5005, #5006); with a party mapping, the parties the binding relies on are written by an administrator only, and a party of a mapped template is validated against it on every write (#5013, #5042); the SCIM 2.0 service provider at `/scim/v2/`, off by default, serves only the clients `[[scim.client]]` declares (#5014, #5015), and just-in-time creation of a provisional person is off by default per issuer (#5016); a bound representative reaches only the EHR of the subject it represents (#5086); a system caller holds `system/` scopes only and commits into an EHR only as a declared `[[authz.system_client]]` (#5100); a federation caller is admitted only under its `[[authz.federation.agreement]]`, the Wabvpz Art. 15f roles are refused, a MyHealth@EU contact point reaches only the patient of its treatment relationship, and a caller above its agreement's `caller_rate` is answered `429` (#5101, #5102, #5106, #5107, #5120, #5149); a Basic user never carries a `system/` scope (#5003, GHSA-jhg2-jwjp-hq74), and `scopeless_subjects` and `role_claims` hold per issuer (#5047, GHSA-pfgx-xq28-2629); a DPoP proof is accepted once across replicas (#5072); a `patients` token whose `act` names someone other than the patient is refused (#5259); the management surface answers a refused binding with `403` (#5250). (l): every access record of an authenticated request carries the binding outcome with its fields, a delegated access records `acting_mode = "delegated"`, every refused request is an access record with its `refused-*` code, refusals of tokens that failed verification are budgeted by source network, and the three renderings carry the binding fields (#5043, #5118, #5119, #5139, #5140, audit migrations 0023 to 0025); the recorded client is the one the issuer profile admitted (#5194). (g): a deleted SCIM User's contacts are erased from every version of its `PERSON` (#5178), and the identifier scan reads the element name of an untyped identifier (#5291). (b), (e): the configuration moves to one table per concern with typed durations and sizes, and every key a release before 5.7.0 read is refused at load with its replacement named; `[audit.syslog]` and the four outbound integrations take the family's client TLS table, the outbound integrations one endpoint table whose client honours its `retry` and masks its URL's userinfo in every rendering, and the chart moves to its 25 line, whose boot check now replays an env-valued secret's real value and judges the production overlay's posture again (#5217, #5259, #5331, #5341). (m): the erase reads the database and the multimedia store under their new keys and erases the same inventory (#5259). (a): zlib's CVE-2026-76844, CVE-2026-85091 and CVE-2026-27171 are fixed in the three images by the trixie-security package (#5137, #5152), the PostgreSQL image builds on the 2026-11-09 respin of `postgres:18.6` (#5332), and its krb5 CVE-2026-112321, CVE-2026-112322, CVE-2026-112323 and CVE-2026-119079, which have no Debian fix, are judged `not_affected`: the first three sit in `libgssrpc` for `kadmind`, neither of which the image installs, and the fourth in a KDC's request decoding, which PostgreSQL never performs (#5344, `security/vex/postgres-os.openvex.json`). No risk added to the register |
| 30 | 2026-11-11 | Reviewed for release candidate 5.7.0-rc3 against the security-relevant paths changed since 5.7.0-rc2. (d): a request whose `[audit] purpose_header` names a purpose of use its IHE IUA access token does not state is refused with `403` and recorded (#5323); a contact point's TRC patient is read through one typed identifier (#5195). (l): the access record takes the purposes of use and the professional roles the access token states (#5323, audit migration 0026) and records a contact point's request message id (#5011); a purpose the token states marks an emergency access. (b): the configuration is redacted by its secret types alone, so every URL and issuer identifier renders with its credentials masked in `config check`, `ferroehr report`, `GET /management/env` and `GET admin/config`, with no key-name scan beside the types (#5322); the annotated default configuration is generated from the configuration types and held to them by a check (#5316). (a), (e): every outbound client is built by `ferrohealth-smart`'s `OutboundClient` from its endpoint table, its TLS refusal named under the table's `tls` key (#5324); the family crates move to their newest releases, `ferrohealth-smart` 0.18.0 among them (#5320); the chart and the deployment artifacts pin FerroPIX 0.0.26 and FerroTERM 0.4.5 by index digest (#5351); the thirteen MIT Kerberos CVEs of MITKRB5-SA-2026-001 in the PostgreSQL image are judged `not_affected` (#5374), and the five OpenSSL 3.5.7 CVEs of 2026-11-10 are judged `not_affected` in the three images: neither program of the `ferroehr` and `ferroehr-viewer` images maps `libssl.so.3` or `libcrypto.so.3`, and the PostgreSQL server's TLS never reaches the AES-GCM-SIV, QUIC or CMS code (#5393). No risk added to the register |
| 31 | 2026-11-13 | Reviewed for release candidate 5.7.1-rc1 against the security-relevant paths changed since 5.7.0. (d): the authorization policy moves from `ferroehr.toml` into the CDR. Who may do what beyond the role gate is coded content of demographic parties (a `CAPABILITY` coding a `openehr_access` operation, a `client_id` identifier, an acts-for relationship), read on every request from each replica's copy, with no restart: system clients and their writes, imports and exports (#5436, #5432), the backend and DEMOGRAPHIC client lists and the clients `ferrohealth-smart` 0.24.1 asks about while it classifies a token: a client persons sign in through (`sign_in_persons`), a client or RFC 8693 actor that acts for a person (`act_for_persons`) and a system caller admitted without a resource scope (`access_without_scope`), each answered from the replica's copy of the grants, with `503` when the store cannot answer (#5437), Basic users' roles and scopes, a Basic user now being a credential alone (#5438), the subject-audit, access-service, import and identifier-read privileges, whose four `[authz.rbac]` role names are removed so a role a token names grants none of them (#5521), trusted import systems, data origins, change-feed readers and SCIM clients (#5439), federation agreements, whose legal checks are judged at commit (#5440), and just-in-time admission (#5441); the keys that held them refuse boot as unknown keys. The audit category map, the EHDS Art. 3(3) access delay and the Cedar policy set become admin registers, versioned and audited, and an ABAC deployment on the embedded engine permits nothing until its policies are written (#5442). The risk changes with the move: the authority to grant passes from whoever edits the configuration file and restarts the server to whoever holds `[authz.rbac] admin_role`, and a grant is in force on the next request. The register gains C13 for that risk. Its controls: `[authz.grants] allowed` caps what the CDR may grant, `commit_composition` alone by default (#5435); only `admin_role` writes or reads a policy party, and demographic AQL hides one from every other caller (#5434, #5450, #5474, #5485); a `hold_roles` grant naming a privileged role is refused (#5438); the one new trust key, `[authz.rbac] first_admin`, names the Basic user that holds `admin_role` and the product scope from the file, so a deployment without a role-asserting issuer has a first administrator to write the first policy parties, and a name that is no Basic user refuses the start (#5438); a request whose grants cannot be read is refused with `503` (#5435). A system caller no longer imports without a grant (#5432), and an import or export grant reaches an EHR whose subject names no namespace only through the coded `no_subject_namespace` value, never as a wildcard (#5530). A representative reads a patient's EHR through a `patients` issuer only while their `PERSON` holds a live representation of that patient, which the patient can grant and revoke for their own record (#5446); once the representation ends or is deleted, a former representative is refused and never taken for the patient (#5532, party migration 0038). The register gains C14 for the patient-side admission of a representative. (d): the SMART discovery document describes exactly one user-facing issuer, never a `machines` issuer (#5426); one `[server] public_base_url` takes the place of the SMART, SCIM and DPoP URLs, and a DPoP proof's `htu` must name it (#5465); FerroEHR takes `ferrohealth-smart` 0.22 and its siblings, whose role-issuer and described-issuer checks replace FerroEHR's own (#5417, #5422, #5465), and then `ferrohealth-smart` 0.24.1, `ferrohealth-authz` 0.17.0, `ferrohealth-session` 0.19.0, `ihe-atna` and `ehds-logging` 0.18.0, `ihe-iti` 0.9.0 and `ferrobridge-term` 0.10.0 (#5437); an `[[auth.party]]` table without a party source is refused (#5408). (b): every issuer FerroEHR's own keys name renders its userinfo masked (#5418, GHSA-gwh2-7hjm-4pj4), the v5.7.0 removal aids are deleted (#5463), and the reference configuration lists 855 keys, 920 in 5.7.0, and names the 10 a deployment must set (#5455). (l): the access record classifies through the audit category register and names the client the policy grants admitted (#5442, #5436). (a), (b): the chart moves from 25.0.1 to 32.0.0, published for this candidate as 32.0.0-rc1: it loads the default demographic definitions, drops the keys removed above and the values that only restated a default, and takes `config.server.public_base_url` (#5428, #5436, #5437, #5438, #5439, #5440, #5442, #5455, #5462, #5465). Risks added to the register: C13 and C14 |
| 32 | 2026-11-28 | Reviewed for release candidate 6.0.0-rc1 against the security-relevant paths changed since 5.7.1-rc1. (d): the access evaluator decides every request that reaches an EHR over the person's access directives and the controller's `ACCESS_POLICY`, the embedded Cedar engine and `[authz.abac]` removed (#5515); care relationships are `PARTY_RELATIONSHIP`s with a role, a provider and the episodes they cover, decided per datum in every read and query (#6055, #6414, #6415), attested ones limited by data scope and confidentiality (#6078); a controller marks a whole record restricted, excludes a named person and refuses a conflict of interest (#6057, #6077); a representative is admitted on a stored representation with its basis and provider (#6079, C14); a clinician outside their care relationships is admitted only on a justification of the access policy with a stated reason, recorded and shown to the patient, an emergency justification lifting only what its `emergency_override` holds (#6587, C2); FerroEHR reads the caller from the token's standard claims under named issuers, takes own access from the party binding alone, and the patient portal is removed (#6080, #6140, #6432, #6484); a SMART on openEHR session is narrowed to its launched episode (#6417). (e): every TLS connection offers X25519MLKEM768 first (#6602), and every outbound TLS table verifies a chain by its root, a chain to `trust_roots_file` connecting only once a CRL or OCSP check cleared it (#6814, #6821). (f): versions, checkpoints and seals are signed with ML-DSA-65+Ed25519 and a classical signing key refuses the start (#6600); both audit logs are written once and sealed in signed windows (#6242). (l): every record is written before its response and `[audit] fail_mode` is removed (#5747), with C5's likelihood updated for #5762; the access record names the care ground and the justification, and carries no guest (#6173, #6587, #6490). (b): FerroEHR requires PostgreSQL 19 (#6217), each migration set is one baseline (#6139), nothing it writes or sends is named after the product (#6143), and the reference configuration lists 672 keys, 920 in 5.7.0, and names the 8 a deployment must set. (a): the dependency and image findings are judged in the OpenVEX statements (#6068, #6711), and the chart moves to 43.1.2-rc1 with `caRevocation` beside each mounted CA and FerroPIX 0.0.50 (#6821, #6823). No risk added: C2 and C14 name the new controls, and C5 no longer waits on #5762 |
| 33 | 2026-11-28 | Reviewed for release candidate 6.0.0-rc2 against the security-relevant paths changed since 6.0.0-rc1, which was tagged and not published, so revision 32 carries it: none of the declared paths changed. (a): the release run of 6.0.0-rc1 stopped when its notes reached GitHub's release body limit and its advisory performance step failed the run; the notes over the limit are now summarised, a plan check refuses notes that would not fit, and every step of a release candidate's performance job continues past a failure (#6858, #6859). The chart moves to 43.1.2-rc2. No risk added |
| 34 | 2026-11-29 | Reviewed for release candidate 6.0.0-rc3 against the security-relevant paths changed since 6.0.0-rc2, which was tagged and not published, so revisions 32 and 33 carry it: none of the declared paths changed. (d): where the party and clinical domains are separate databases, the server warns at boot that a commit cannot re-read the party grants it was decided on at its commit statement, and C2 names that window (#6854). (a): the release run of 6.0.0-rc2 stopped at publish for want of its logging performance record, as the logging evaluation set two removed `[audit]` keys; the evaluation runs again, a release candidate always attaches its record, and the publish check reads its assets from one list whose self-test refuses an asset of an advisory job with no record writer (#6866). The chart moves to 43.1.2-rc3. No risk added |
| 35 | 2026-12-06 | Reviewed for release candidate 6.0.0-rc4 against the security-relevant paths changed since 6.0.0-rc3. (d): once a withdrawal of a grant, role, scope, client, caller fact, representation, membership or login binding has answered, a per-party access fence refuses every clinical write decided under it, where the party and clinical domains share a database and where they are separate databases, which closes the window revision 34 named, and C2 names the fence (#6851, #6854); the binding and grant revision singletons give way to per-key and per-party stamps and a commit takes the party revisions on its gate read, with every decision unchanged (#6875, #6973, #6838); a read that runs again on its party copies writes its access records once, when it is the answer (#7012). (f): a retired signing certificate is ML-DSA-65+Ed25519 only: a classical one stops the boot, and a signature a classical key made no longer verifies (#7087). (e): TLS certificate authentication with ML-DSA certificates is held by tests on the REST listener, the ITI-20 syslog connection and the outbound client (#7085); under `production` the new `unverified_database` gap refuses a database URL to a host on the network short of `sslmode=verify-full`, every PostgreSQL connection the product ships is TLS 1.3 with the server verified, and the hosted sandbox's database box serves TLS alone (#7115). (l): `[audit.access_log.witness]` deposits each access-log checkpoint with an external append-only witness, and a contradiction or a refused deposit fails the run with an alert (#7059); the ITI-20 `AuditEvent` codes the assurance level as the eIDAS level's URI (#7027); an access-log entry's digests are sent as bytes and its parts are cut in one pass, with every stored column, digest and seal unchanged (#7079, #7111); audit migration 0009 sets the analyze thresholds of the append-only audit tables (#6932); an ITI-81 token search waiting for the index catch-up keeps no audit connection (#7031); FerroEHR takes `ihe-atna` and `ehds-logging` 0.43 (#7095). (a): the `ferroehr-postgres` image builds on the re-pointed `postgres:19.0` (#6918), and its findings and those of the published images are judged in the OpenVEX statements (#6896, #6993, #7035, #7073); the chart moves to 43.2.2-rc4: it deploys FerroBRIDGE with its state store, keys, identity source and custodian (#6935), and runs FerroTERM 0.5.0, FerroBRIDGE 0.0.34 and FerroPIX 0.0.60 by digest (#7114, #7115). No risk added |
| 36 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc5 against the security-relevant paths changed since 6.0.0-rc4. (d): a care relationship is decided per subject on every path that reads it, a write to one the caller may not read answers `404` before any precondition, and every write of one needs the `write_care_relationship` grant for its provider and target kind (#7205, #7216, #7262, GHSA-rjw3-cghq-45jm); the authentication layer carries the request's caller in one task-local scope, confirms the grants copy once per writing request, lets an EHR create and a stored query store ride the clinical statement, and a transaction raises a party's access fence once, with every decision unchanged (#7138, #7104, #7171). (e): the `unverified_database` refusal carries the family's shared transport rule from `ferrohealth-config` 0.5.2 as its source, with the same URLs refused (#7123); the chart carries the Azure Blob Storage and Google Cloud Storage blob store secrets in its Secret, refuses them inline, and no longer judges a boolean as a secret by its name (#7317, #7326). (h): the decode of a large COMPOSITION body, the blob digests and the encode of an expanded answer run on the blocking pool, so a large body holds no async worker (#7225). (l): every served subject keeps its access record when two writers mark one response (#7232); an access-log batch writes in time that grows with its entries (#7154); the search index follows the log every tenth of a second under load, rests at once a second while the logs are idle, and an ITI-81 page reads a bounded tail by key, with audit migration 0010 (#7166, #7200, #7307); the index derives an entry's search tokens once per batch and holds its lock only for the copy, with every index row unchanged (#7213, #7235); new search tokens are stored in one order, with audit migration 0011, so two writers cannot deadlock (#7268, #7272); FerroEHR takes `ihe-atna` and `ehds-logging` 0.44.1 (#7274). (a): the `ferroehr` and viewer images build on the distroless base of 2026-12-06 (#7084), `serde_json` 1.0.157 fixes RUSTSEC-2026-0649 and RUSTSEC-2026-0650 (#7180), and the image findings are judged in the OpenVEX statements (#3708, #7131); the chart moves to 44.1.2-rc5 and runs FerroTERM 0.6.0, FerroBRIDGE 0.0.35 and FerroPIX 0.0.61 with its chart 0.5.25 by digest (#7258, #7319). No risk added |
| 37 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc6 against the security-relevant paths changed since 6.0.0-rc5, which was tagged and not published, so revision 36 carries it: none of the declared paths changed. (a): the release run of 6.0.0-rc5 stopped at its crate SBOM leg, which stamped a crate version that `cargo package --locked` could not lock beside `ehds-logging`, so its GitHub release stayed a draft; the leg now runs only for a release, the only tag that publishes the `openehr-*` crates, and a pre-release is published without crate SBOMs (#7333). The chart moves to 44.1.3-rc6. No risk added |
| 38 | 2026-12-08 | Reviewed for release candidate 6.0.0-rc7 against the security-relevant paths changed since 6.0.0-rc6, which was tagged and not published, so revisions 36 and 37 carry it: none of the declared paths changed. (a): the 6.0.0-rc6 vulnerability record stopped the release on four glibc findings published that day, which had no judgement yet: CVE-2026-136270, the `OUTPUT_CHARSET` variable the dynamic loader leaves for an AT_SECURE program, is judged `not_affected` in the `ferroehr` and `ferroehr-viewer` images, whose one program carries no setuid, setgid or capability bit; CVE-2026-145112 (a double free in `regcomp` and `regexec`), CVE-2026-146837 (a `catopen` directory traversal through `LANG`) and CVE-2026-146838 (a buffer overflow in `wcrtomb` and `wcsrtombs` in a CP1255 locale), which Debian has not fixed for trixie, are judged `not_affected` in the three images, since neither program imports those functions or leaves the C locale, and in `ferroehr-postgres` no file imports `catopen`, no client reaches glibc's matcher and no CP1255 locale is installed (#7337, `security/vex/ferroehr-os.openvex.json`, `security/vex/postgres-os.openvex.json`). The `ferroehr-postgres` image carries glibc 2.41-12+deb13u6, which fixes CVE-2026-136270, and its `:main` build, which had stayed on 2.41-12+deb13u5 because it was rebuilt only on a change to its files, now rebuilds daily and is tagged whichever image a run builds (#7342). The `serde_json` judgements of `security/vex/rust-releases.openvex.json` name 6.0.0-rc7 as the upgrade, since 6.0.0-rc5 and 6.0.0-rc6 have no release page. The chart moves to 44.1.4-rc7. No risk added |
| 39 | 2026-12-10 | Reviewed for release candidate 6.0.0-rc8 against the security-relevant paths changed since 6.0.0-rc7. (d): a client-credentials caller is bound by every restriction a person scopes to a named professional or a role on its reads, queries and exports, and the SMART discovery document declares it with the `ferroehr-restriction-binds-system` capability (#7365); a SMART `composition-` read scope bounds the rows of an AQL query inside its one statement, so counts, limits and paging see only admitted rows (#7406); the administrator's existence check tells a deleted EHR from a restricted one (#7367); a system client listed under `[[authz.strong_clients]]` passes the person-assurance minimum on its strong client authentication, held to its TLS client certificate where the table sets `certificate_bound`, and the access record names the exemption (#7366, #7397). (e): FerroEHR takes `rustls` 0.23.48 and `http` 1.6.0, and `ferrohealth-server` 0.16.5 installs the family provider as the rustls process default, so a client built over the rustls defaults, the multimedia S3 and ITS-REST clients included, falls back to X25519 again with a peer that lacks X25519MLKEM768 (#7434). (l): the access record names the RFC 8693 actor chain of every token that carries `act`, bound or not (#7364); audit migration 0012 gives the search-token function a PostgreSQL 18 form with the same rows, ordering and grants, and changes nothing on PostgreSQL 19 (#7435); FerroEHR takes `ihe-atna` and `ehds-logging` 0.45.0 and `ihe-iti` 0.40.0 (#7335). (a): `serde` moves off the yanked 1.0.229 (#7335), and the 5.7.0 `ferroehr-postgres` image's glibc `OUTPUT_CHARSET` finding is judged in the OpenVEX statements (#7084); the chart moves to 44.1.7-rc8, names PostgreSQL 18 or 19, and runs FerroPIX 0.0.62 with its chart 0.5.26 by digest (#7435, #7436). No risk added |
| 40 | 2026-12-10 | Reviewed for release candidate 6.0.0-rc9 against the security-relevant paths changed since 6.0.0-rc8, which was tagged and not published, so revision 39 carries it: none of the declared paths changed. (a): the 6.0.0-rc8 vulnerability record stopped the release on CVE-2026-148636, published the day before, which had no judgement yet: quadratic time in Perl's `CPAN::Meta::YAML` on a YAML value with a long run of whitespace, judged `not_affected` in the `ferroehr-postgres` image, where only the CPAN and test toolchain loads that module and nothing runs it (#7459). The chart moves to 44.1.8-rc9. No risk added |
| 41 | 2026-12-12 | Reviewed for release candidate 6.0.0-rc10 against the security-relevant paths changed since 6.0.0-rc9. (m): `ferroehr db erase --confirm` refuses while any other session is connected to a database it would erase: it waits up to five seconds for closing sessions, then names those still connected and deletes nothing, blobs included, and it checks each database again just before its schemas are dropped, where a connected server made the erase fail on a deadlock (#7509). (l): the chainer and the reservation reconciler rest while the logs are idle and wake on this replica's writes, with the two-minute grace before a held record is resolved unchanged (#7478); a change-feed read that serves no event discloses no personal electronic health data and writes no access record, while its scope and grant are still checked and a refused read is still recorded (#7478); FerroEHR takes `ihe-atna` and `ehds-logging` 0.48.0 and `ihe-iti` 0.42.0 (#7524, #7526). (d): FerroEHR takes `ferrohealth-smart` 0.42.0 and `ferrohealth-session` 0.40.0 (#7524). The chart moves to 44.1.9-rc10. No risk added |
| 42 | 2026-12-17 | Reviewed for release candidate 6.0.0-rc11 against the security-relevant paths changed since 6.0.0-rc10. (l): each access-log entry is written once with its ITI-81 search tokens and search indexes on its own row, the index copy `audit.access_log_index` and its `503` catch-up are removed (#7552), and an entry keeps no column another column decides (#7634); a clinical write and an EHR create whose audit store shares the clinical database write their entries in their own statement and commit once, with no reservation (#7557, #7611); `[audit.store] gather_writers` sets the gathered writes in flight (#7154), and a population request's entries go to a writer of their own (#7659); an AQL statement that served several EHRs writes one entry with a member per EHR, each carrying only its own EHR's categories, origins and counts (#7667); a stored query's definition is a system record, since it holds no personal electronic health data, and running a stored query keeps its access-log entry (#7677); a system record's write and the access log's intake send less and lock no token row, with the stored columns, digests and search tokens unchanged (#7710, #7721); each entry is still written once and durably before its response; the default console filter writes a request-log line only for a refused or failed request, with every access record unchanged (#7546); FerroEHR takes `ihe-atna` and `ehds-logging` 0.49.0 and `ihe-iti` 0.45.0 (#7552). (d): a riding request is routed through the API routes again when it runs again, below the body limit and the audit, with its answer and access record unchanged (#7680); FerroEHR takes `ferrohealth-smart` 0.45.0, `ferrohealth-session` 0.43.0 and `ferrohealth-server` 0.17.0 (#7684). (h): a large `DV_MULTIMEDIA.data` is decoded as the commit streams in, so the server never holds the body and its base64 text together, and `[record.multimedia] part_concurrency` defaults to 2 (#5955). (a): the images build on the distroless base of 2026-12-13, the glibc resolver finding CVE-2026-148716 is judged `affected` with the action to leave the `no-aaaa` resolver option unset (#7590), an image built from source links only crates compiled from its own build context (#7617), and the toolchain moves to Rust 1.100.1 (#2278). (k): each image build keeps the stripped binary's symbols in a separate debug file that a release attaches; the image stays stripped (#7547). The chart moves to 44.1.12-rc11, running FerroTERM 0.6.1 and FerroBRIDGE 0.0.36 (#7645). No risk added |
| 43 | 2026-12-21 | Reviewed for release candidate 6.0.0-rc12 against the security-relevant paths changed since 6.0.0-rc11. (a): the `ferroehr-postgres` image builds on the re-pointed `postgres:19.0` digest (#7813); the thirteen SQLite findings Debian has not fixed for trixie are judged `not_affected` there, since only liblastlog2 links SQLite and nothing runs it (#7759, `security/vex/postgres-os.openvex.json`); CVE-2026-150246 in shadow is judged `affected` in the image of 5.7.0 and earlier and fixed by the 6.0.0 image (#7695, `security/vex/postgres-releases.openvex.json`); CVE-2026-156182 in libxml2, a NULL dereference in the regular-expression engine of the XML Schema validator, is judged `not_affected`, since none of the five files that link libxml2 loads an XML Schema (#7953, `security/vex/postgres-os.openvex.json`). (d) and (g): `POST {ext}/admin/patient-list` is admitted as a read, takes its search in the body so no search value is in a URL or a log line, masks each subject id to its last four characters, and records each EHR and `PERSON` it shows in the access log (#7762); `POST {ext}/message/import-check` takes the import's scope and writes nothing (#7791). (b) and (e): the viewer is a Laravel for Rust app in the same distroless image as user 65532; it seals its cookies with an `APP_KEY` the chart takes only from a Secret and refuses to render without, and its egress admits the CDR's API port, DNS and, with OIDC on, the issuer on 443, and no longer the management port (#7761). (l): a clinical write whose guarded statement writes its own access-log entries takes no audit connection it sends nothing on (#7743); an ITI-81 page reads its render policy and shared parts once, with audit migration 0018 and every served record unchanged (#7722); FerroEHR takes `ihe-atna` and `ehds-logging` 0.50.0 and `ihe-iti` 0.45.1. (e): FerroEHR builds on rustls 0.23.49, whose servers pick the key exchange group by their own rank, a post-quantum group first, so every listener agrees on X25519MLKEM768 with a client that offers it, and the clients still offer X25519MLKEM768 first (#7933). The chart moves to 45.0.0-rc12. No risk added |
| 44 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc13 against the security-relevant paths changed since 6.0.0-rc12. (l): the ITI-81 search names each `AuditEvent` by its logical id, and `GET /fhir/r4/AuditEvent/{id}` reads one record under the admin role, refuses any id outside the form it writes with the same `404` as an unknown record, and is recorded as a read of the log naming the record and its EHR; nothing stored changes (#7876). (d): a care relationship create takes its subject from its address and refuses a body that carries a `source`, so the relationship written is always the addressed person's (#7978); the access policy checks a code of an HL7 code system against its bound value set by the code system's canonical URL (#7986). (d) and (g): the viewer edits a record's access directives through the CDR's `EHR_ACCESS` update with `If-Match`, reads the audit trail under the signed-in user's own access, and shows a patient there by the patient list's masked subject id, never by the identifier the record holds, while its Export hands that user the CDR's own FHIR Bundle, with the identifiers the records hold (#7836, #7866, #7973). A direct `PUT` refuses the change types that belong to a CONTRIBUTION with `400`, so no version states a synthesis, a restoration or a conversion that its request does not make (#5033). (b): the viewer's sign-in page shows an account only where the operator writes one in `[sign_in.demo_account]`, which is off by default, refuses to start without `[sign_in] basic`, and is written in the hosted sandbox's file, whose account is public and whose data is reset every night (#7993). (g): the viewer's cohort count shows a count below 10 as fewer than 10 (#7884), and its retention page shows each patient by name, sex, date of birth and masked subject id (#7886). (d): the viewer gives a role of the access policy to a party under the signed-in user's own rights, with the reason in the version's audit (#7871). (d) and (e): the viewer launches a listed SMART app from a record: it reads the EHR's status under the user's session first, registers the context at FerroSMART with the `private_key_jwt` assertion of its `[oidc]` client, sends the browser only the single-use `launch` value and logs none; the key stays on the server, and the viewer refuses to start when `[launch]` lists an app without `[oidc]` or a signing key (#7779). (d) and (g): the viewer's Legal marks tab places and lifts a restriction of processing, records an objection to research processing, and holds and releases a composition, each through the CDR's own registers and under the signed-in user's rights (#7837). (f): the viewer draws a record the CDR refuses it as a refusal, where 6.0.0-rc12 drew it as an empty record (#8041); its edit forms keep what they do not show or what a save does not change, where the composition form of 6.0.0-rc12 dropped it (#8022, #8023); and a FLAT or STRUCTURED commit stores each link, term mapping and other reference range once, where 6.0.0-rc1 to 6.0.0-rc12 stored them twice (#8024), and a read names each stored node once (#8042). (d): the viewer declares the purpose of use its operator configures in `[cdr] purpose_of_use`, in the header the CDR names (#7779), and states no reason, so where the policy rests on care relationships the CDR refuses it more, never less (#8025). Known and open, as in 6.0.0-rc12: the refusal of an emergency access without a reason, and of a caller without a care relationship, answers `404` for a record its person restricted and `403` for another, so who knows that the record exists can tell the restriction (#8052). No risk added |
| 45 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc14 against the security-relevant paths changed since 6.0.0-rc13, which was tagged and not published, so revision 44 carries it: none of the declared paths changed. (a): the 6.0.0-rc13 vulnerability record stopped the release on two findings disclosed around its cut, which have no Debian fix (#8076). CVE-2026-120664, quadratic work in OpenSSL's certificate path validation when an application's verify callback accepts errors, is judged `not_affected` in the `ferroehr` and `ferroehr-viewer` images, whose programs never load OpenSSL, and `affected` in `ferroehr-postgres`: PostgreSQL's own callbacks accept no error, and libldap's does when an operator configures LDAP authentication over TLS and sets `TLS_REQCERT allow`, which nothing FerroEHR ships does; the statement says to leave that option at its default. CVE-2026-144715, an overflow in the Kerberos database library kadmind uses, is judged `not_affected`: the image holds no Kerberos server. (d): the item tags of an EHR, its contribution list with the total, one contribution by its id, and a cohort query follow the access decision, as every other read does. (f): two people who tag one object at the same time both keep their tag, by an `ETag` on the object's tag list and an `If-Match` on its write (#8027). (d): the viewer states a purpose and a reason again where the CDR refuses a record for want of a care relationship or a reason, in an emergency too, which revision 44 names as open (#8025); they go with the requests for that one record, for 15 minutes or until the user ends it, and the CDR decides on them. (e): that reason may hold health data, so it stays in the viewer's session on the server and reaches no cookie, address, page, log line or span (#8025). The chart moves to 45.0.0-rc14. No risk added. Corrected on 2026-12-23, after the cut: against a real CDR the viewer of 6.0.0-rc14 does not offer the form for a purpose and a reason, because it does not ask for the refusal's code (#8082), so 6.0.0-rc14 still sends no reason and the CDR refuses it more, never less |
| 46 | 2026-12-23 | Reviewed for release candidate 6.0.0-rc15 against the security-relevant paths changed since 6.0.0-rc14. (b) and (d): the chart names the CDR's management surface to the viewer and admits its port in the viewer's egress policy, on its own port when `config.management.listen` sets one; the viewer's Server pages read that surface under the signed-in user's own rights, and the CDR answers it for the admin role alone (#7900, #7906, #7910, #7911, #7912, #7913, #7915). (l): the viewer shows an administrator every access to every record in a range of days, with no patient and no accessor in the address, and asks the CDR to verify the log's chain (#7868); the CDR records each search, each patient a page names and each entry opened. (d): a refusal no longer tells a record its person restricted from another, which revision 44 names as open: a caller a later step would refuse anyway is told that step's refusal for both (#8052). A directory names only the objects its reader may read, on every route and in AQL, an update never removes a reference its writer may not read, and a folder version whose reader may not read everything it names is served without its signature. The viewer asks the CDR for the code of a refusal and offers the form for a purpose and a reason, which 6.0.0-rc14 never did (#8082). The end of a care relationship written by the viewer leaves the day itself out, so the carer's access stops at once (#8028). (f): the CDR refuses the old ordinal shape in a v2-namespace operational template under every profile (#5258). The stacks run FerroTERM 0.7.8. Known and open: when a read of the CDR fails, the viewer's own log names the path of the page, which can hold an EHR id (#8109). The viewer ends no TLS of its own, by decision: a proxy in front of it does, and the upgrade page says how the plain hop between the two is protected (#8108). No risk added |
| 47 | 2026-12-24 | Reviewed for release candidate 6.0.0-rc16 against the security-relevant paths changed since 6.0.0-rc15. (d): the version of a party and of a record's access settings that is in force is the one added last, on the trunk or on a branch (#8318); a User's state and roles are written in one version set on the version the request read, and a deactivation goes through without the attribute changes that would refuse it (#5625); an unmerge from the patient index gives a person's record subjects back from the `PERSON` that holds them (#5693); a code an access rule rests on is refused unless the terminology server confirms it, and a request that turns on an attested role the server cannot decide answers `503` (#6078). What an operator compares after the upgrade stands in the release notes. Every read of a record under a restriction of processing is refused; some still answered (#8046). An export by a subject id that several EHRs name is refused (#8261). (d) and (l): a refusal for want of a role names that role and the caller's own to a request that asks for details, and a refusal about a record or a party names neither (#8124); three new routes tell a caller about themself or name no person (#8238, #8287, #8158), and the count of what a directive's scopes cover needs the grant of the settings read (#8158). (b): the viewer believes a forwarded header only from the proxies it names, and the CDR can record the address of the person behind the viewer (#8108, #8119); a Caddy overlay serves the quickstart over HTTPS (#8108). (e): the viewer's log names no address of a page, which revision 46 names as open (#8109), and the audit search takes a `POST`, so no patient stands in a request line (#8006). (f): an ambiguous parameter, a version named by its number alone, an interval without its flags, and content or codes a template excludes are refused (#8187, #8186, #8185, #8184). The images' binaries are compiled with no build cache (#7827). The stacks run FerroTERM 0.7.10, FerroPIX 0.0.68, FerroSMART 0.24.0, Keycloak 26.8.3 and ZITADEL v4.23.2, the last two for security faults of the provider (#8098, #8099). Known and open: a dump, a load or an integrity check of a large repository can run into the request limit (#8162, #8163); the latest version of a composition, an `EHR_STATUS` or a directory is still read from the trunk (#8318). No risk added |
| 48 | 2026-12-26 | Reviewed for release candidate 6.0.0-rc17 against the security-relevant paths changed since 6.0.0-rc16. (l): **the residual risk of C5 is raised to medium for two kinds of query.** An AQL query over parties is recorded without the parties it served, in every release since 5.1.0, and a `SELECT DISTINCT` without the EHRs; who asked, when and how many rows are recorded. The first was found by reading the code, and its repair comes with the next release candidate; the second has none yet. A record names what the operation addressed on a refusal too, and a streamed dump or load is recorded under the request that started it, with its own outcome (#8162). (d) and (e): a server that only verifies its schema takes a login of `ferroehr_verifier`, which reads which migrations ran and nothing else, so the serving pod of the chart's production overlay holds no credential that can change a schema; the server refuses to start when the role reaches more (#8391). (b): the one Basic user `first_admin` names starts without a `PERSON` while no issuer has a party table, with a warning; any other is refused as before (#8387). (d): the party list, a new extension, serves what the caller may read, shows a party that grants something or names a client to an administrator alone, and masks a person's identifiers but for the account (#8350); the list of codes nobody could check needs the grant of the version's own read (#8184). (f): a write whose headers or attestations hold what the server cannot store is refused (#8244), a damaged archive is refused whole (#8191), and a FLAT or STRUCTURED read that cannot show all content is refused (#8348). The availability of records no longer rests on the patient index (#8336), and a database restored by the book starts (#8366). The stacks run FerroPIX 0.0.73, which repairs a fault that let one subscriber change or stop the feed of another. Corrected in the texts: FerroEHR encrypts no field, and the threat model names the forms in which the serving role owns the tables (#8375, #8374). Known and open: a second subscription that is behind can join two patients again for a while (#8392). Extent: the declared paths and the fragments of the changelog since 6.0.0-rc16 were read. No risk added |
| 49 | 2026-12-28 | Reviewed for release candidate 6.0.0-rc18 against the security-relevant paths changed since 6.0.0-rc17. (d): **who may change and read the access settings of an EHR is repaired** (GHSA-3wrg-mwff-8x6m). Nobody deletes an `EHR_ACCESS` (#8521); an import and an attestation are held to who may write the settings (#8522, #8523); the controller alone changes the subject of an EHR that holds exclusions or a marking (#8524); a COMPOSITION route serves no other object (#8525); ended exclusions, the reason of a refusal and the subject of a status the caller may not read stay with those who may read them (#8526, #8527, #8528, #8529). 5.x is affected in part and gets no repair. Rules on an archetype reach records loaded from an archive (#8463), and a cohort result that does not name its EHRs is withheld (#8530). (l): the residual risk of C5 stays medium for a `SELECT DISTINCT` without the ids and an aggregate over more than 10,000 parties; every other query over parties names whom it served (#8429, #8430). (j): 78 of the 133 extension operations are gone, and what only the operator of the server used is a command (#8418). The viewer believes two forwarded headers and no other (#8445). (b): a patient index whose merges are not followed is a named gap that stops a `production` server (#8333). The chart opens the HL7 v2 port of FerroBRIDGE to named sources alone, and says when the messages are not encrypted (#8475). Extent: the list of the declared paths, the changelog since 6.0.0-rc17 and the change of GHSA-3wrg-mwff-8x6m were read. No risk added |
| 50 | 2026-12-29 | Reviewed for release candidate 6.0.0-rc19 against the security-relevant paths changed since 6.0.0-rc18. (d): **five faults in who may read and change data are repaired,** all found in the manufacturer's own review, with no known use. An access rule judges every version of an object by what that version states, and a stricter policy decides the requests under way (GHSA-4jfr-xcw5-q2j3, #8591, #8590, #8592, #8594, #8620). A person, a representative and an app for one patient read no person but themselves in a query, learn nothing of other records and write no shared definition (GHSA-m242-78qh-g42r, #8595, #8620). A CONTRIBUTION, an EHR Extract and an archetype upload need the scope of what they do (GHSA-r3xq-8m7q-7mfp, #8596, #8597). An import judges each party as the party's own route does, and an import into an existing EHR meets its restriction of processing, its active status and its rules (GHSA-6c8h-xqx9-7344, #8598, #8599). The patient identity feed ties a patient to no `PERSON` of another one (GHSA-6cpf-vf98-w2xp, #8600). They bear on C2, C13 and C14, whose ratings stay: the repairs restore the controls the register names. **5.x is affected by the first four and gets no repair;** each advisory names what can be done there. Rests that stay are named in the advisories: a caller who knows the id of an object or EHR can tell that it exists; under `record.subject_index = "local"` a number the index moved still finds the EHR filed under it. (b): the chart and `docker-compose.production.yml` run on four database logins, and the serving ones cannot change the schema (#8373). (l): the record of an administrative act names the EHR and the patient (#8365), and each audit record names its request (#8435). (m): what was erased or lifted after a backup is done again after its restore (#8361), and a server that kept running notices a restored database for its search tokens (#8571). C12: with `[pix]` the server sends an identifier of a `PERSON` tied to nobody to the site's own patient index, to ask whose it is (#8600). Extent: the list of the declared paths, the opening of each changelog entry since 6.0.0-rc18 and the five advisories were read. No risk added |
| 51 | 2026-12-29 | Reviewed for release candidate 6.0.0-rc20 against the security-relevant paths changed since 6.0.0-rc19. (d): a person or a representative on HTTP Basic holds the `patient/` scopes granted to their `PERSON` and no others, on the records their binding names (#8555); the directives of a record hold in its access log, and the two change item tags on what they inserted alone (#8555). (c), (f): a server with `deployment.profile = "production"` names where it keeps the sealed journal of withdrawals or accepts the gap by name, and a restored database is not served before what was withdrawn is in force again (#8361); an import does not bring an erased EHR back (#8709); the erasure of an EHR reaches its attested versions and a commit under way (#8670), and takes no image another record names (#8703). What still comes back or stays after an erasure is open and named in the release notes (#8686, #8695, #8718, #8719, #8721). (h): a migration that waits for a lock lets reads and writes pass and ends after five minutes with nothing of it applied (#8652). A request that states an EHR in a form the server does not use, or holds `U+0000`, is refused (#8182, #8661). The images: two SQLite findings of the `ferroehr-postgres` image are judged `not_affected` (#8730). Extent: the list of the declared paths and each changelog entry since 6.0.0-rc19 were read. No risk added |
| 52 | 2026-12-31 | Reviewed for release candidate 6.0.0-rc21 against the security-relevant paths changed since 6.0.0-rc20. (d): the coded name of a `ROLE` and the type and identifiers of an `ORGANISATION`, which the access policy reads, are written by an administrator or a SCIM client with the grant for it, in any template (#5621); an AQL query that reads what the caller's scopes do not cover, a path below `e/ehr_status` included, answers `403` (#8752); a patient who is also a representative opens their own record, and the record of the person they represent stays closed to that token (#8771). (c), (f): a load and an import no longer bring back what was erased here (#8695, #8719), and the party store names no erased person (#8686, #8692, #8693). (h): the erasure of an EHR reads the outbox once and its archive by an index, so it ends beside a large store (#8775, #8785); five indexes are built while commits go on. The surface is smaller by the extension operations of #8418. The chart and the compose files run FerroPIX 0.0.77 and FerroBRIDGE 0.0.49, and FerroSMART 0.27.1, which closes two notices of its own (#8741, #8756). (h): templates, FLAT and STRUCTURED documents and the answers in those forms have a largest size, and a refusal names the limit it met; (e): each session that writes sets `log_error_verbosity` to `terse` where its login may, and the server warns at start where the setting is missing; the views of an access-log entry of a person and a representative leave out the name of a stored query. Open and named in the release notes: #8711, #8718, #8721. Extent: the list of the declared paths and each changelog entry since 6.0.0-rc20 were read. No risk added |
| 53 | 2027-01-01 | Reviewed for release candidate 6.0.0-rc22 against the security-relevant paths changed since 6.0.0-rc21. (d): a `relay` grant lists the issuers of the professionals it may name, and one without the list goes on in this candidate with a warning (#8589); a first login creates a professional only under a grant that names who they are (GHSA-97vp-xm99-9337, #8831). A document names an image only where its writer may read a document of the same EHR that holds it (GHSA-49c8-f2xv-7rcj, #8712). What a patient or a representative writes through a system is stored as theirs under a grant with the origin `person`, and under that grant the system replaces nothing a professional inserted (#8822). (c), (f): after a restore with a journal of withdrawals, what was made and erased after the backup is not taken in again, a document that was moved is erased with the record it went to, and the identity feed makes no person who was erased (#8696, #8711, #8721); a restriction holds an erasure back (#8711). (h): a journal of withdrawals that does not answer is noticed within five seconds, and the acts that need it are refused (#8660); what ends a hold or a restriction does not wait for it (#8664). The files of the journal no longer tell an erasure by their size (#8659). A dump and a load keep a restriction, a hold and an objection, and an archive that does not say which records were bound is refused (#8828). An expanded read answers without an image the object store has lost and counts it; an image whose bytes do not match its digest still refuses the read (#8826). The chart and the compose files run FerroPIX 0.0.79, the chart FerroBRIDGE 0.0.50, and the FerroSMART overlays FerroSMART 0.28.2, which holds six security repairs of its own (#8818, #8832, #8848, #8861). A request during which the access settings of its EHR change is asked for again and stores nothing, where it names an image or reads or writes a directory (#8838). The server and `ferroehr db migrate` check before the first migration that the database connections keep their session settings, and refuse to go on when one does not (GHSA-hfc3-cm3x-94h8, #5589). Open and named in the release notes: #8718, #8829, #8843, #8854, #8865, #8867. Extent: the list of the declared paths and each changelog entry since 6.0.0-rc21 were read. No risk added |
| 54 | 2027-01-01 | Reviewed for release candidate 6.0.0-rc23 against the security-relevant paths changed since 6.0.0-rc22. (d), (f): a pseudonym the patient index takes away from a patient leaves their `PERSON`, and a record nobody can place opens by no patient's number and takes no new document until somebody answers (GHSA-xj3c-8j6v-3642, #8840). A number the index states for two patients stays with the patient who has it, whoever opens either record is told, and a caller who has the number alone gets no record by it (#8857, #8863). A merge of a patient with a sign-in or a representative waits for an administrator, who approves what was shown by its digest (GHSA-w5fv-3jc7-xwf3, #8867), the merges that stand are listed (#8869), and a number the index withdraws meanwhile finds no record (#8878). Whoever may read a record is told when its documents can be another patient's or be missing (#8877). Documents are moved out of a record in doubt by a named decision, and not when a restriction, an attestation or a hold came in beside it (#8847, #8864). (h): one refused patient holds back no other of a message, and a stopped commit of the feed is tried again (#8865, #8866); a refill keeps the patients' numbers, and a store that lost them refuses a look-up by number (#8881). A query text states only our own constants and a template id the store holds, and never a value of a request (#8870). The chart and the compose files run FerroPIX 0.0.80 (#8893). Open and named in the release notes: #8718, #8829, #8843, #8854, #8863, #8869, #8882, #8885, #8896, #8907, #8908. Extent: each changelog entry since 6.0.0-rc22 was read. No risk added |
