- RUSTSEC-2026-0620, a wrong scalar multiplication in the AVX-512 backend of
  `curve25519-dalek`, is judged not to affect FerroEHR for the 4.1.3 that
  rPGP 0.21 carries (`security/vex/rust-advisories.openvex.json`): 4.1.3
  compiles that backend only on a nightly compiler, and every shipped
  build uses the pinned stable toolchain. The fixed 5.1.0 is out of reach
  until rPGP moves to it.
