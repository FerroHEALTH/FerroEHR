- An AQL query with a path below `e/ehr_status` in any clause needs a
  `composition-` scope with read permission over every template
  (`composition-*.r`), as `GET /ehr/{ehr_id}/ehr_status` does, and answers `403`
  without it (GHSA-fwp7-wm6p-xvmr, CWE-863).
