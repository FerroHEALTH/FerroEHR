- The PostgreSQL image, the CI database image and the compose files build on
  the rebuilt `postgres:19.0` (`sha256:f8f9045d…`), a same-version respin with
  Debian's newer base packages; the image built from it carries none of the
  krb5 and zstd findings that Debian has since fixed for trixie. The 38
  statements of `security/vex/postgres-os.openvex.json` whose findings no
  longer fire on the respun base are removed.
