# VEX statements

Vulnerability Exploitability eXchange documents, in [OpenVEX](https://openvex.dev)
format, asserting the exploitability of specific findings in the images this
project publishes.

A VEX document is not a way to silence a scanner. It is the machine-readable form
of an argument, and it carries the argument with it: each statement names the
vulnerability, the product, a `status`, a controlled-vocabulary `justification`,
and an `impact_statement` a reader can check. The alternative — an ignore list —
records the decision without the reasoning, which decays into a list nobody can
re-evaluate.

## Rules

- **`not_affected` needs a justification from the OpenVEX vocabulary**, and the
  `impact_statement` must say concretely why the code is unreachable in *our*
  usage. "Low risk" is not a justification.
- **A finding we can fix is fixed, not VEXed.** These documents exist for
  findings in inherited upstream layers, where the fix belongs to someone else.
- **Re-check on every base-image bump.** When an upstream image rebuilds its
  bundled binaries, statements about them become obsolete and the entries go —
  a stale `not_affected` is worse than no VEX at all.
- The scanners consume these files (`trivy --vex`), so a statement that stops
  being true stops being invisible: the finding returns and the gate fails.
- **An `affected` statement leaves its finding visible.** `trivy --vex`
  removes a finding only for `not_affected` or `fixed`; an `affected` finding
  stays in every scan with its action statement beside it in the release
  record, which is intended: it applies to the reader until the fix ships.
- **Every finding a release ships carries a statement.** The release pipeline
  scans each image and server binary with no severity floor and unfixed
  findings included, and `scripts/checks/vex-coverage.sh` refuses the release
  while a finding has no statement here that judges it: `not_affected` with a
  `justification` or `impact_statement`, `affected` with an `action_statement`,
  or `fixed`. Products are named `pkg:oci/<image>` and
  `pkg:cargo/ferroehr-server`, and a statement matches a finding by its
  `vulnerability.name` or an `aliases` entry.

## Documents

| File | Subject | Authored |
|---|---|---|
| `ferroehr-os.openvex.json` | The Debian packages the `ferroehr` and `ferroehr-viewer` images inherit from `gcr.io/distroless/cc-debian13:nonroot` (glibc and the gcc-14 runtime libraries), one statement per CVE naming both images. Each argument rests on what the one program in each image loads and imports: `libgcc_s`, `libm` and `libc` only, no `dlopen`, no C++. CVE-2026-8674 (the stub resolver's long search domain) is `affected` in libc6 `2.41-12+deb13u4`, which the images of 5.7.0 and earlier releases carry; both programs resolve names through `getaddrinfo`, Debian fixes it in glibc `2.41-12+deb13u5`, and the distroless bases of 2026-11-26 and 2026-12-06 carry the fix, so its action is the upgrade to 6.0.0, with the resolver settings that hold until then. Three zlib findings (CVE-2026-27171, CVE-2026-76844, CVE-2026-85091) are `affected` in zlib1g `1:1.3.dfsg+really1.3.1-1+b1`, which the images of 5.6.3 and earlier releases carry through their distroless digest; neither program loads zlib, but Debian fixes the three in trixie-security and the distroless base of 2026-11-08 carries the fix, so their action is the upgrade to 5.7.0. The OpenSSL findings in libssl3t64 of the advisories of 2026-11-10, 2026-11-17, 2026-11-24 and 2026-12-01 are `not_affected`: neither program maps libssl.so.3 or libcrypto.so.3, and their TLS is rustls. The glibc converter and `glob` findings and the libstdc++ file-stream finding are `not_affected` on the same import tables. CVE-2026-124851 in libzstd1 `1.5.7+dfsg-1`, which Debian fixes in trixie-security (DSA-6657-1) and the distroless base of 2026-11-26 carries, is `not_affected` in the earlier images: neither program maps libzstd.so.1, and the server's only Zstandard symbols are weak `ZSTD_trace_*` hooks left unresolved. Debian fixes thirteen of the OpenSSL findings in openssl 3.5.10-1~deb13u1, which the pinned distroless base does not carry yet. | by hand |
| `postgres-os.openvex.json` | The Debian packages of the `ferroehr-postgres` image, one statement per finding, each naming the Debian packages it covers as subcomponents. Seven are `affected` with an action statement: three libxml2 findings and two glibc converter findings (the ISO-2022-CN-EXT decoder, CVE-2026-121758, and the IBM1390 and IBM1399 encoders, CVE-2026-124024), which any database session is taken to reach through PostgreSQL's XML functions; CVE-2026-107778, which a `gss` entry in `pg_hba.conf` reaches; and CVE-2026-35190, which an operator's `ssl_ciphers` value beginning with a `SUITEB` keyword reaches. The OpenSSL findings of the advisories of 2026-11-10, 2026-11-17, 2026-11-24 and 2026-12-01 (in libssl3t64, openssl and openssl-provider-legacy) are otherwise `not_affected`: across every ELF file of the image, only the openssl program imports the QUIC, DTLS, DANE and CMS entry points they need, the server's TLS over TCP never selects AES-GCM-SIV or AES-SIV, pgcrypto offers neither, and the image never runs the openssl program or loads the legacy provider. The eight libxml2 findings CVE-2026-137067 to CVE-2026-137082 are `not_affected`: five are in the xmlTextReader, which none of the five ELF files that link libxml2 imports, one needs a parser context reused after a SAX1 parse, which no program in the image makes, and two are code that libxml2 2.9.14, the upstream version of Debian's package, does not contain. CVE-2026-156182, in the regular-expression engine of libxml2's XML Schema validator, is `not_affected`: none of those five ELF files loads an XML Schema. Debian fixes thirteen of those OpenSSL findings in openssl 3.5.10-1~deb13u1, which the image installs at its next build; the two it has not fixed are CVE-2026-121481 and CVE-2026-95690. The three xz-utils findings Debian tracks as TEMP-0000000-071C74, TEMP-0000000-6EAC3E and TEMP-0000000-BA0480 (the LZMA2 encoder, the x86 BCJ filter and the multithreaded encoder) are `not_affected`: the server does not link liblzma, libxml2 imports only its decoder for files PostgreSQL never opens, and only the xz, zstd, dpkg-deb and apt tools, which no process of the image runs, import the encoders. The only Perl the image runs is postgresql-common's pg_wrapper, which `/usr/bin/psql` names and the entrypoint reaches on the first start, so each Perl statement names the modules it loads; CVE-2026-15534 in the regular-expression engine is `not_affected` because pg_wrapper matches only the psql arguments, `PGCLUSTER` and postgresql-common's configuration. The krb5 findings of the 1.22.4 advisories are in the KDC and kadmind, which the image does not carry, except CVE-2026-144713 in the `auth_to_local` mapping, which neither postgres nor libpq calls; the File::Path, Module::Load and CPAN::Meta::YAML findings are in modules pg_wrapper never loads; the SQLite findings are in the shell, which is not installed, in an extension or compile option the library is built without, or in a library only liblastlog2 links; the ICU finding is in a converter no program of the image opens, clones or sets a substitution string on; one less finding is in its `-R` filter, which nothing in the image starts, and the other (CVE-2026-158802) is in the parsing of an OSC type number, which less 668 does not contain. | by hand |
| `rust-advisories.openvex.json` | The Rust dependency advisories: the three accepted by the advisory gate, and any a lock-file-reading scanner reports for a crate our feature set never compiles (none today). Each statement additionally carries a `ferroehr:reachability` block — our own extension, since OpenVEX defines none — naming the crates the affected package is reached through. | **generated** |
| `rust-releases.openvex.json` | A Rust dependency vulnerability that a published release carries and a later release fixes, judged per release line so the published-image scan of the earlier release has a judgement while the finding stays visible. CVE-2026-115905 in `zip` 9.0.4 is `affected` in the server binary and the `ferroehr` image of 5.5.0 and earlier; its action statement is the upgrade to 5.6.0, which locks `zip` 9.1.3. CVE-2026-124851 in the Zstandard 1.5.7 that `zstd-sys` 2.0.16 and 2.1.2 compile into the server binary of 3.0.0 to 5.7.0 is `not_affected` (`vulnerable_code_not_in_execute_path`): the flaw is in the decoder, those releases build reqwest without its `zstd` feature so no response is ever decoded as zstd, and the server's own response compression runs only the encoder; 6.0.0 links Zstandard 1.6.0. CVE-2026-140014 (GHSA-8wcq-xq25-7fhm) in `cookie` 0.18.2, whose PrivateJar seals the viewer's session cookie, is `affected` in the `ferroehr-viewer` image of 5.7.0 and earlier 5.x releases; its action statement is the upgrade to 6.0.0, which locks `cookie` 0.18.3. RUSTSEC-2026-0649 and RUSTSEC-2026-0650 in `serde_json` are `affected` in every release through 5.7.0 and 6.0.0-rc4, whose `raw_value` feature reaches them; their action is the upgrade to 6.0.0-rc7, the first release candidate since the fix with a published release, which locks `serde_json` 1.0.157. | by hand |
| `postgres-releases.openvex.json` | The Debian findings that the `ferroehr-postgres` image of a published release carries and the image built from main no longer does, judged per release line so the scheduled record of the published image has a judgement while the finding stays visible. Each of the 36 statements is `affected` and names the package versions of the 5.7.0 image as subcomponents: the krb5, glibc, libzstd and shadow findings that Debian fixed for trixie after 5.7.0 was built. The action statement is the upgrade to 6.0.0, whose image installs those fixes at build time. Delete a statement once no supported release carries its finding. | by hand |

## The hand-written OS documents

The two OS documents argue from the bytes in the image, so they go stale when
the image changes. `ferroehr-os.openvex.json` rests on the linked libraries
and imported symbols of the two Rust programs, and each statement that does
carries those facts as data in a `ferroehr:linkage` block (our own extension,
like `ferroehr:reachability`): the exact DT_NEEDED set with the loader per
architecture, `rpath: false`, the imports it rules out by name
(`forbidden_imports`) or prefix (`forbidden_import_prefixes`, `_Z` for any C++
symbol), the symbol versions it rules out (`forbidden_version_prefixes`), and
byte strings the file must not contain (`forbidden_strings`).
`scripts/checks/vex-linkage.sh` reads those facts off each binary
with `readelf` in the release lane, for both programs on both architectures,
after the strip and before the image is built, and refuses the release when a
binary contradicts a statement; its `--self-test` drives the detector over
synthetic `readelf` listings and over every import the document rules out. A
statement whose prose changes changes its block in the same edit, and the
document's `version` and `timestamp` move with it. `postgres-os.openvex.json` rests on what
the PostgreSQL 18 server, the upstream entrypoint and the `gosu` wrapper load
and run, and on the configuration FerroEHR ships (`pg_hba.conf`, no XML in the
schemas, no LDAP, Kerberos or PAM authentication). On every base bump or
Debian security update, rerun the release scan over a candidate image and
re-read every statement whose package changed; a statement whose finding no
longer fires is deleted.

## A judgement trivy does not apply

The gates hand these documents to `trivy --vex`, so a statement takes effect
only when trivy applies it. Trivy 0.73.0 to 0.76.0 keeps a finding whose
package has a dependency cycle among its dependents (#5158): its walk from the
package to the image treats a component whose dependents are all on the
current path like one with no dependent at all, and fails safe to "affected".
The `ferroehr-postgres` image carries a full dpkg database, whose `Depends`
form two such cycles (`libc6` with `libgcc-s1`, `libssl3t64` with
`openssl-provider-legacy`). So no `not_affected` statement for `libc6`,
`libgcc-s1`, `gcc-14-base` or `zlib1g` in `postgres-os.openvex.json` changes
what the gate reports, while the statements for every other package apply.
The distroless images have no dependency graph, so every statement in
`ferroehr-os.openvex.json` applies. This is why the scheduled scan raised the
`zlib1g` findings in #5137.

`scripts/security/vex-applied.sh --image <name>=<ref>` scans an image for both
platforms with and without the documents, under the same flags, and names
every `not_affected` or `fixed` judgement the second scan still reports. Run
it after adding a judgement for the postgres image. A judgement it names
still counts for the release record (`vex-coverage.sh` reads the documents
itself), but the gate keeps the finding: a fixable one is fixed by the
rebuild, as for any other. On 2026-11-08, over the published images, it
applied 237 of 266 judged findings of `ferroehr-postgres` per platform (the
29 left are the `libc6`, `libgcc-s1` and `gcc-14-base` ones) and 44 of 44 of
`ferroehr`.

## The image reference each scan passes

A `pkg:oci/<image>` product binds only to an image Trivy read from the
registry, because Trivy names a scanned image by the registry digests it read
it under, and a local image or saved archive has none (its report's
`Metadata.RepoDigests` is empty). So every scan of a published image names it
the same way, as `ghcr.io/ferrohealth/<image>@sha256:<index digest>` with
`--platform linux/amd64` or `--platform linux/arm64`:

| Scan | Reference | VEX applied by |
|---|---|---|
| `image-scan.yml`, the gate | the index digest `:latest` resolves to, both platforms | `trivy --vex` |
| `image-scan.yml`, the record | the index digests of `:latest` and `:main`, both platforms | `scripts/checks/vex-coverage.sh` |
| `scan-and-tag.yml`, `ferroehr` and `ferroehr-viewer` | the index digest the build pushed, both platforms | `trivy --vex` |
| `scan-and-tag.yml`, `ferroehr-postgres` | the index digest the build pushed, both platforms; the local build `ferroehr-postgres:scan-<arch>` in a run that pushed none | none: a rebuild clears each finding |
| `release.yml`, the record | the index digests the release pushed, both platforms | `scripts/checks/vex-coverage.sh` |
| `scripts/security/scan-images.sh` | the index digest `$SCAN_TAG` resolves to, both platforms, printed with each count | `trivy --vex` |
| `scripts/security/scan-images.sh --candidate` | the local ref as built | none, as for any local image |

The two records judge each finding against the documents themselves, by
product name, so their verdict does not depend on how Trivy names the image.
On 2026-12-07, with Trivy 0.73.0 and these documents, 6.0.0-rc4's `ferroehr`
for linux/amd64 reported 0 findings at the gate's floor in each registry form
(the tag, the index digest and the platform digest), and the same image saved
from podman and scanned as an archive reported CVE-2026-107494 and
CVE-2026-124709, which `ferroehr-os.openvex.json` judges `not_affected`. A
scan of a local image therefore reports every finding a `pkg:oci/` statement
judges; read its count against the release record, never against the gate.

## The generated document

`rust-advisories.openvex.json` is produced by
`scripts/security/vex-generate.sh` from two inputs, and must never be edited by
hand:

- **`deny.toml`** `[advisories].ignore` — the authoritative set of advisory
  ids. It is the gate that actually decides whether a build passes, so it is
  the only place the id list may live.
- **`security/vex/rust-advisories.toml`** — the reasoning: the OpenVEX
  `status`, the controlled-vocabulary `justification`, and the
  `impact_statement` for each id.

Two lists that must agree is exactly the shape this repository has already been
bitten by (a second advisory ignore list at `.cargo/audit.toml` that nothing
read and that had drifted to a different set of ids). So the generator refuses
to emit anything unless the two sets match in **both** directions, and
`scripts/checks/vex-advisories.sh` — the `vex` CI job — regenerates the
document and fails on any difference. Adding an ignore to `deny.toml` without
publishing its justification is a red build, not an oversight nobody notices.

Agreement is not the same as truth, though: an ignore and its justification stay
in perfect agreement while a dependency upgrade quietly resolves the advisory
underneath both. `scripts/checks/advisory-exceptions.sh` (in the `cargo-deny` CI
job, where the dependency graph is resolvable) closes that half — it promotes
cargo-deny's `advisory-not-detected` diagnostic to an error, so an exception that
has outlived its finding fails the build instead of ageing into a false claim.

And a statement can be in agreement, describe an advisory that still fires, and
still argue from a dependency path that is not the real one. That happened here:
the `rsa` statement asserted the crate was reached only through `openidconnect`,
where RSA verifies with a public key, while `cargo tree -i rsa` had shown a
second path through `pgp`, where an RSA operation would be a private-key one —
which is what the advisory is about. So each statement carries its path as data
(`carriers`, `workspace_roots`) and `scripts/checks/vex-reachability.sh` — also
in the `cargo-deny` job — compares both sets against the graph cargo resolves,
exhaustively in both directions. They travel into the published document as a
`ferroehr:reachability` block on each statement, so a consumer reads the same
claim the gate checks.

To change a statement: edit `rust-advisories.toml` (and `deny.toml` if the id
set changes), bump the document's `version` and `timestamp`, then run
`bash scripts/security/vex-generate.sh`. If the change is about where a crate
enters the build, `carriers` and `workspace_roots` come from
`cargo tree -i <crate>[@<version>] --workspace --all-features --target all -e
normal,build,dev` — the gate will not accept a set you have not read off the
graph.

### Why lock-file-only findings are in there

The last section of `rust-advisories.toml` carries advisories `cargo-deny`
never raises — because it resolves cargo FEATURES — but which a scanner reading
`Cargo.lock` alone does report. Those are precisely the findings that reach a
downstream consumer with no explanation attached anywhere in this repository,
which is the reason a published VEX document is worth more here than a comment.
They are deliberately absent from `deny.toml`'s ignore list: an ignore for an
advisory the gate never raises records nothing and would start applying
silently if the tool ever became lock-file-based. The generator enforces that
too.
