- `PUT {extensions}/ehr/{ehr_id}/ehr_access` replaces an EHR's `EHR_ACCESS` with `If-Match`, as the
  `EHR_STATUS` update replaces its object. The server writes the caller as the committer, and the
  write meets the same gate-keeper rule and refusals as an `EHR_ACCESS` CONTRIBUTION.
