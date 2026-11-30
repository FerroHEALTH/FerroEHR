- The PostgreSQL image, the CI database image and the compose files build on
  the rebuilt `postgres:19.0` (`sha256:4ea94de5…`), a same-version respin with
  Debian's newer base packages; the image built from it carries none of the
  krb5 and zstd findings that Debian has since fixed for trixie. Three
  statements of `security/vex/postgres-os.openvex.json` whose findings no
  longer fire on any published or candidate image are removed.
