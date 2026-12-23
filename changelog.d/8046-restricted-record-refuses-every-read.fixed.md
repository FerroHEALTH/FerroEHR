- Every read of a record under a restriction of processing (GDPR Art. 18)
  answers `403 processing-restricted`. `GET /ehr/{ehr_id}`, the lookup by
  subject, a versioned container, the contributions and the item tags of such a
  record still answered `200`. A tag on a restricted object is not written or
  deleted either.
