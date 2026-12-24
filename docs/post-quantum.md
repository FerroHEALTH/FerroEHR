<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Post-quantum inventory

This page lists every cryptographic use in FerroEHR, the family crates it
runs on and its release workflows, the algorithm each uses, and whether it
resists a cryptographically relevant quantum computer. The machine-readable
copy is `conformance/post-quantum.tsv`: after its `#` comment lines, one row
per use with five tab-separated columns: `use`, `algorithm`, `safe` (`yes`
or `no`), `pq_standard` (the standard that defines the post-quantum form, or
`no standard yet`) and `location`. Every change that adds, removes or
changes a cryptographic use updates the file in the same pull request, and
`scripts/render/post-quantum.sh` rewrites the table below and the README
badge from it. CI fails when the table, the badge or a location named in the
file disagrees with the tree.

## The sources

- **NIST IR 8547 (final):** ECDSA, EdDSA and RSA signatures (§4.1.1) and
  ECDH, DH and RSA key establishment (§4.1.2) are deprecated after 2030 and
  disallowed after 2035. Symmetric primitives with at least 128 bits of
  classical security, AES-128 and up, SHA-256 and HMAC-SHA-256 among them,
  stay (§4.1.3). FIPS 203, 204 and 205 define ML-KEM, ML-DSA and SLH-DSA.
- **The EU coordinated implementation roadmap (NIS Cooperation Group,
  v1.1):** a use case is high-risk when its confidentiality must hold for
  10 years or more, which health records need, and high-risk use cases
  complete the transition by 31.12.2030 (§4.2). After 2030 they use no
  quantum-vulnerable public-key mechanism stand-alone, and standardised
  hybrid solutions are recommended (§4.1).
- **RFC 10024:** the TLS 1.3 hybrid group X25519MLKEM768 (codepoint
  0x11EC), within the hybrid design of RFC 9954.
- **RFC 9980:** post-quantum OpenPGP. **RFC 9964:** ML-DSA for JOSE and
  COSE. **RFC 9881:** ML-DSA in X.509.

A row is `safe` when every key it depends on is established or verified by
a post-quantum or hybrid mechanism, or when it is a symmetric primitive at
128 bits or more. A row whose post-quantum form has no standard yet counts
as not safe and stays out of the badge, which counts the safe rows of the
rows a post-quantum standard covers; the `no standard yet` rows of the table
below are the rest.

## What FerroEHR does

The REST and viewer listeners come from `ferrohealth-server` 0.17, which
offers X25519MLKEM768 first in the TLS 1.3 key exchange, then X25519, P-256
and P-384 for a peer that lacks the hybrid group. Both binaries start through
its `run::Run`, which installs that provider as the rustls process default
before the job runs (`ferrohealth-server` 0.16.5). The lockfile holds no
other TLS library, so every other rustls user in FerroEHR takes the same
order from the process default: the clients FerroEHR builds itself (the
ITI-20 syslog connection and the multimedia S3 client), the outbound
integration clients built through `ferrohealth-smart`, the other family
clients and the PostgreSQL connection of `sqlx`. rustls's own default order
puts P-384 before X25519, and no manifest enables the
`prefer-post-quantum` feature, which rustls 0.23.48 retired. The PostgreSQL
connection agrees on the hybrid group when the server's TLS library offers
it.

The server side of a handshake picks the group. A rustls server from
0.23.49 on picks by `NamedGroup::rank`, whatever order the client lists: a
post-quantum group first, then P-384, P-521 and X448, then X25519 and
P-256, in TLS 1.2 as in TLS 1.3. So the listener agrees on X25519MLKEM768
with every client that offers it, and FerroEHR's clients agree on
X25519MLKEM768 with every peer that supports it. With a peer that lacks
the hybrid, the classical group is the peer's choice: P-384 from a rustls
peer that supports it, which is no weaker than X25519.

Tests show the listener agreeing on X25519MLKEM768 with a client that offers
it and on X25519 with a client that offers only that
(`app/ferroehr-rest/tests/it/server_tls.rs`), and the syslog connection, the
outbound integration client and the S3 client agreeing on X25519MLKEM768
with a peer that offers it beside X25519, and on X25519 with a peer that
offers only that (`app/ferroehr/src/system_log/syslog.rs`,
`app/ferroehr/tests/it/post_quantum.rs`). Each of those clients offers
X25519MLKEM768, X25519, P-256 and P-384 in that order, recorded from its
`ClientHello`. The S3 client, built inside `run::Run` over the process
default, agrees on P-384 with a rustls peer that offers P-384 beside
X25519. The peer is `ferrohealth_server::test_peer::KxPeer`
(`ferrohealth-server` 0.17.1).

The key exchange protects what a session carries against an attacker who
records it now and decrypts it later, the risk the roadmap gives first
place. The certificate signatures that authenticate a peer are ML-DSA
where the certificates are. RFC 9881 (October 2025, Proposed Standard)
defines ML-DSA keys and signatures in X.509 certificates. The TLS 1.3
signature schemes for ML-DSA are defined by draft-ietf-tls-mldsa-06, which
waits in the RFC Editor queue
(<https://datatracker.ietf.org/doc/draft-ietf-tls-mldsa/>, read
2026-12-05), and IANA's TLS SignatureScheme registry assigns them
`mldsa44` 0x0904, `mldsa65` 0x0905 and `mldsa87` 0x0906
(<https://www.iana.org/assignments/tls-parameters/tls-signaturescheme.csv>,
read 2026-12-05). rustls 0.23 with the aws-lc-rs provider, the provider of
`ferrohealth-server`, signs and verifies all three and loads a PKCS #8
ML-DSA key.

Tests hold this over material whose every key is ML-DSA-65
(`testkit::ml_dsa::MlDsaPki`), so a completed handshake can only have
signed and verified with ML-DSA. The REST listener presents an ML-DSA
certificate and admits a client whose ML-DSA certificate its
`client_ca_file` CA signed (`app/ferroehr-rest/tests/it/server_tls_ml_dsa.rs`).
The ITI-20 syslog connection and the outbound integration client verify an
ML-DSA chain to their `trust_roots_without_revocation_file` root and present
an ML-DSA client identity (`app/ferroehr/src/system_log/syslog.rs`,
`app/ferroehr/tests/it/post_quantum.rs`). The badge counts the certificate
rows in the configuration where the operator's certificates are ML-DSA; a
deployment with ECDSA, RSA or Ed25519 certificates authenticates with those,
and the rows are then not post-quantum safe for it.

An outbound connection verifies the peer's chain by the root it ends at
(`ferrohealth-server` 0.16 `PlatformTls`). A chain to a root of
`trust_roots_file` or `trust_roots_without_revocation_file` is verified by
webpki on every operating system, so it can carry ML-DSA certificates. A
chain to a platform root goes to `rustls-platform-verifier` 0.7. On Linux it
verifies with webpki over the same provider and reads its roots from
`SSL_CERT_FILE` and `SSL_CERT_DIR` when either is set
(`src/verification/others.rs`, `rustls-native-certs` 0.8
`load_native_certs`). The macOS verifier refuses ML-DSA
(FerroHEALTH/FerroSYS#470), and no test shows the Windows verifier taking
it. FerroEHR ships for Linux alone (`.github/workflows/release.yml`:
`x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`;
`.github/workflows/build-image.yml`: `linux/amd64` and `linux/arm64`), so
the platform-root row counts as safe on those release targets. A Linux test
(`app/ferroehr/tests/it/post_quantum.rs`, `platform_root`) runs the
outbound integration client with no trust roots in a child process whose
`SSL_CERT_FILE` names an ML-DSA-65 root, and the client reaches a peer whose
chain is ML-DSA-65 throughout; with another ML-DSA root named there, the
handshake fails.

## JOSE signatures

`ferrohealth-smart` 0.41 signs and verifies every JWS in its `jws` module,
ML-DSA-44, ML-DSA-65 and ML-DSA-87 (RFC 9964, `AKP` keys) among the
algorithms. What it accepts on a verification is the list it is given:

- **Access tokens and DPoP proofs:** an issuer's `algorithms` and
  `[auth.dpop] algorithms` default to RS256, RS384, PS256, PS384, ES256 and
  ES384. An ML-DSA parameter set is accepted where a list names it.
- **The viewer's sign-in ID Token:** the relying party's default is RS256 to
  PS512, ES256, ES384 and EdDSA; the viewer adds the three ML-DSA parameter
  sets to it.
- **Client assertions:** a key signs with the algorithm of its kind, an
  ML-DSA key (RFC 9881 §6) with its parameter set and an RSA key with RS384.

`[auth] post_quantum_only = true` in `ferroehr.toml`, a key of the
`ferrohealth-smart` section, narrows every algorithm list of a JWT issuer
and of `[auth.dpop]` left at its default to the three ML-DSA parameter
sets when the section resolves, and stops the start when a list names
another algorithm. It is off by default, for the issuers that still sign
classically. The viewer has no such switch: `[oidc] algorithms = ["ML-DSA-65"]`
in its own file, or the parameter sets the provider signs with, accepts an ID
Token signed with ML-DSA alone. The viewer signs its SMART launch
client assertion with ML-DSA when its key is an ML-DSA key, as the
FerroSMART overlay's `docker/ferrosmart/secrets.sh` makes it, and the
outbound client credentials grant does so with an ML-DSA key in
`private_key_file`.

The badge counts the JOSE rows in that configuration: `post_quantum_only`
on, the viewer's `[oidc] algorithms` naming ML-DSA alone and ML-DSA keys for
the client assertions. A deployment that sets neither accepts the classical algorithms
the rows name, and those rows are then not post-quantum safe for it.

The OpenPGP signatures FerroEHR makes (`VERSION.signature` in `pgp` mode,
the access-log checkpoints and bundles and the system-log seals) are the
RFC 9980 composite ML-DSA-65+Ed25519 (algorithm ID 30) through
`ferrohealth-openpgp-pq`, and a classical signing key is refused at boot
(#6600). Verification against the current and retired keys takes
ML-DSA-65+Ed25519 certificates alone (#7087): a classical certificate in
`retired_key_files` stops the boot, and a classical signature does not
verify. The verification of imported access-log bundles and checkpoints
takes the algorithm each trusted system's certificate holds, the peer's
choice, so the inventory scores it in two rows: safe against a system whose
certificate is ML-DSA-65+Ed25519 (`versioning/signature/trust.rs` tests and
`app/ferroehr/tests/it/access_log_imported.rs`), not safe against one whose
certificate is classical. Licence token verification accepts
ML-DSA-65+Ed25519 anchors through the same path (#6607) and stays `no` while
the Licensor's anchors are Ed25519, until a hardware token can hold an
ML-DSA key.

## The inventory

| Use | Algorithm | Safe | Post-quantum standard | Location |
|---|---|---|---|---|
| TLS 1.3 key exchange of the REST listener | X25519MLKEM768 with a client that offers it; with one that does not, the classical group rustls 0.23.49 ranks highest of those both sides support: P-384, then X25519 or P-256 | yes | RFC 10024 | `ferrohealth-server tls, app/ferroehr-rest/src/lib.rs (serve_full)` |
| TLS 1.3 key exchange of the clients FerroEHR builds itself: the ITI-20 syslog connection and the multimedia S3 client | X25519MLKEM768 offered first (the process default run::Run installs), then X25519, P-256 and P-384; a peer without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first | yes | RFC 10024 | `app/ferroehr/src/system_log/syslog.rs (repository), app/ferroehr-ext/src/multimedia/blob.rs (from_params)` |
| TLS 1.3 key exchange of the outbound integration clients: the ITI-20 FHIR feed, the PIXm query, the PMIR subscription, the terminology server and the viewer's CDR and OpenID Provider clients | X25519MLKEM768 offered first, then X25519, P-256 and P-384; a peer without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first | yes | RFC 10024 | `ferrohealth-smart client outbound, app/ferroehr/src/system_log/feed.rs, app/ferroehr/src/service/ehr_index/ihe.rs, app/ferroehr/src/service/demographic/identity_feed/subscribe.rs, app/ferroehr/src/service/terminology/fhir.rs, app/ferroehr-viewer/src/cdr/mod.rs, app/ferroehr-viewer/src/viewer.rs` |
| TLS 1.3 key exchange of the family clients: the issuer key sets, the viewer's OpenID Provider, the OTLP export, the FerroPULSE report (TLS 1.3 alone since ferrohealth-usage-report 0.8.0) and the CRL and OCSP sources of the revocation check (since ferrohealth-server 0.16.2, pinned at 0.17.1) | X25519MLKEM768 offered first (the process default run::Run installs), then X25519, P-256 and P-384; a peer without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first | yes | RFC 10024 | `ferrohealth-smart resource, ferrohealth-smart oidc, ferrohealth-telemetry otlp, ferrohealth-usage-report reporter, ferrohealth-server revocation` |
| TLS 1.3 key exchange of the PostgreSQL connection | X25519MLKEM768 first (the process default run::Run installs), agreed when the server's TLS library offers it | yes | RFC 10024 | `Cargo.toml (sqlx tls-rustls-aws-lc-rs)` |
| TLS 1.2 key exchange where min_version lowers the floor, on a listener, an outbound table or [usage_report] | ECDHE over X25519, P-256 or P-384, a listener choosing by the rustls 0.23.49 rank, P-384 first | no | no standard yet | `ferrohealth-server tls (protocol_versions), ferrohealth-usage-report section (min_version)` |
| TLS certificate authentication of the listeners and of the client certificates FerroEHR presents | ML-DSA-44, ML-DSA-65 or ML-DSA-87 in TLS 1.3 with ML-DSA certificates (RFC 9881); ECDSA, RSA or Ed25519 where the operator's certificates hold those | yes | RFC 9881; draft-ietf-tls-mldsa-06 in the RFC Editor queue (IANA TLS SignatureScheme 0x0904 to 0x0906) | `ferrohealth-server tls, ferrohealth-server tls_client, app/ferroehr-rest/tests/it/server_tls_ml_dsa.rs, app/ferroehr/src/system_log/syslog.rs (tests), app/ferroehr/tests/it/post_quantum.rs` |
| Outbound TLS certificate verification, a chain to a root of trust_roots_file or trust_roots_without_revocation_file | ML-DSA (RFC 9881), ECDSA, RSA or Ed25519 certificates, verified by webpki on every operating system, the first with a revocation check | yes | RFC 9881; draft-ietf-tls-mldsa-06 in the RFC Editor queue (IANA TLS SignatureScheme 0x0904 to 0x0906) | `ferrohealth-server tls_client (PlatformTls), ferrohealth-smart client outbound, app/ferroehr/src/system_log/syslog.rs, app/ferroehr/src/outbound.rs, app/ferroehr/tests/it/post_quantum.rs` |
| Outbound TLS certificate verification, a chain to a platform root | ML-DSA (RFC 9881), ECDSA, RSA or Ed25519 on the Linux release targets, where rustls-platform-verifier verifies with webpki over the provider's algorithms; the macOS verifier refuses ML-DSA (FerroHEALTH/FerroSYS#470) and Windows is untested, neither a release target | yes | RFC 9881; draft-ietf-tls-mldsa-06 in the RFC Editor queue (IANA TLS SignatureScheme 0x0904 to 0x0906) | `ferrohealth-server tls_client (PlatformTls), ferrohealth-smart client outbound, app/ferroehr/src/system_log/syslog.rs, app/ferroehr/tests/it/post_quantum.rs (platform_root), .github/workflows/release.yml, .github/workflows/build-image.yml` |
| TLS record protection | AES-128-GCM, AES-256-GCM, ChaCha20-Poly1305 | yes | NIST IR 8547 4.1.3 | `ferrohealth-server tls` |
| VERSION.signature in digest mode | SHA-256 of the canonical form | yes | NIST IR 8547 4.1.3 | `app/ferroehr/src/versioning/signature/signer.rs` |
| VERSION.signature in pgp mode, signing | OpenPGP v6 detached signature over SHA2-512, ML-DSA-65+Ed25519 (RFC 9980 algorithm ID 30); a classical signing key is refused at boot | yes | RFC 9980 | `app/ferroehr/src/versioning/signature/key.rs` |
| VERSION.signature in pgp mode, verification against the current and retired keys | ML-DSA-65+Ed25519 through ferrohealth-openpgp-pq, the current and every retired certificate; a classical retired certificate stops the boot and a classical signature does not verify | yes | RFC 9980 | `app/ferroehr/src/versioning/signature/key.rs, app/ferroehr/tests/it/signing_pgp.rs` |
| Access-log checkpoint and exported bundle signatures | OpenPGP, the signing keyring's ML-DSA-65+Ed25519 key (RFC 9980 algorithm ID 30) | yes | RFC 9980 | `app/ferroehr/src/access_log/checkpoint.rs, app/ferroehr/src/access_log/store.rs` |
| Verification of imported access-log bundles and checkpoints against a trusted system whose certificate is ML-DSA-65+Ed25519 | OpenPGP, ML-DSA-65+Ed25519 (RFC 9980 algorithm ID 30) through ferrohealth-openpgp-pq | yes | RFC 9980 | `app/ferroehr/src/openpgp.rs, app/ferroehr/src/versioning/signature/trust.rs (tests), app/ferroehr/src/access_log/imported.rs, app/ferroehr/tests/it/access_log_imported.rs` |
| Verification of imported access-log bundles and checkpoints against a trusted system with a classical certificate | OpenPGP, the Ed25519, RSA, ECDSA or Ed448 key the trusted system chose | no | RFC 9980 | `app/ferroehr/src/openpgp.rs, app/ferroehr/src/versioning/signature/trust.rs, app/ferroehr/src/access_log/imported.rs` |
| System-log seal signatures | OpenPGP, the signing keyring's ML-DSA-65+Ed25519 key (RFC 9980 algorithm ID 30) | yes | RFC 9980 | `app/ferroehr/src/system_log/seal.rs` |
| Access-log and system-log seal chains and bundle digests | SHA-256 | yes | NIST IR 8547 4.1.3 | `app/ferroehr/src/access_log/seal.rs, app/ferroehr/src/access_log/chain.rs, app/ferroehr/src/system_log/content_digest.rs` |
| Content digests and content keys: the DV_MULTIMEDIA integrity check and blob key, the access-log facts digest and the digest keys of results and settings | SHA-256 | yes | NIST IR 8547 4.1.3 | `app/ferroehr/src/digest.rs, app/ferroehr-ext/src/multimedia/offload.rs, app/ferroehr-ext/src/multimedia/blob.rs, app/ferroehr/src/access_log/stored_form/parts/facts.rs` |
| Licence token verification | OpenPGP cleartext signature by the Licensor's key: the Ed25519 anchors in use; ML-DSA-65+Ed25519 anchors verified the same way | no | RFC 9980 | `app/ferroehr/src/licence/verify.rs, app/ferroehr/src/openpgp.rs, app/ferroehr/src/licence/token.rs` |
| Licence stamp | HMAC-SHA-256 | yes | NIST IR 8547 4.1.3 | `app/ferroehr/src/licence/stamp.rs` |
| Basic password hashing | Argon2id | yes | NIST IR 8547 4.1.3 | `ferrohealth-smart basic, app/ferroehr-rest/src/extensions/access/authn` |
| Access token and DPoP proof verification with [auth] post_quantum_only = true | ML-DSA-44, ML-DSA-65 or ML-DSA-87 (AKP) alone; off (the default), RS256, RS384, PS256, PS384, ES256 and ES384, and an ML-DSA parameter set where an algorithms list names it | yes | RFC 9964 | `ferrohealth-smart config and resource, app/ferroehr-rest/src/extensions/access/authn` |
| Client assertions of the outbound client credentials grant (private_key_jwt) with an ML-DSA key | ML-DSA-44, ML-DSA-65 or ML-DSA-87, the parameter set of the key; with a classical key RS384 (RSA) by default, RS256 to PS512, ES256, ES384 or EdDSA | yes | RFC 9964 | `ferrohealth-smart client assertion, app/ferroehr/src/outbound.rs, app/ferroehr/tests/it/outbound_ml_dsa.rs` |
| Viewer sign-in client assertions (private_key_jwt) with an ML-DSA key, as the FerroSMART overlay makes it | ML-DSA-44, ML-DSA-65 or ML-DSA-87, the parameter set of the key (ML-DSA-65 in the overlay); with a classical key RS384 or ES384 | yes | RFC 9964 | `ferrohealth-session client, docker/ferrosmart/secrets.sh` |
| Viewer sign-in ID token verification with the viewer's [oidc] algorithms naming ML-DSA alone | ML-DSA-44, ML-DSA-65 or ML-DSA-87 alone; unset, ferrohealth-session's own list | yes | RFC 9964 | `ferrohealth-session oidc, app/ferroehr-viewer/src/config/mod.rs` |
| Helm chart signatures | cosign keyless (Sigstore, ECDSA P-256) | no | no standard yet | `.github/workflows/build-chart.yml` |
| crates.io publishing | Trusted Publishing (OIDC token from GitHub, RS256) | no | no standard yet | `.github/workflows/publish-crates.yml` |
| Release, image and chart provenance and SBOM attestations | Sigstore attestation (ECDSA P-256) | no | no standard yet | `.github/workflows/build-image.yml, .github/workflows/release-build.yml, .github/workflows/build-chart.yml` |
