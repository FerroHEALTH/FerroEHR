- **The answer that opens a record says what holds of the whole of it.** `GET
  /ehr/{ehr_id}` and `GET /ehr/{ehr_id}/ehr_status` carry `ferroehr-notices:
  archived=<since>, undone-merge=<since>`: the record is archived, and a merge of its
  patient was undone while nobody has decided whose the documents written meanwhile
  are. The header is absent when neither holds. Body, path and statuses are those of
  ITS-REST. `GET {extensions}/ehr/{ehr_id}/subject` is gone: `EHR_STATUS` names the
  subject and both flags, AQL answers the name, the date of birth and the sex (`SELECT
  p FROM PERSON p WHERE p/details/items/value/id = $subject_id`), and the `Link`
  headers of `GET /ehr?subject_id=…&subject_namespace=…` name the other records of the
  person. The keys `name`, `legal_purposes`, `birth_date` and `sex` of
  `[authz.party_binding.patient]` served that route alone and are gone too: remove them
  from a configuration that sets them, or the server refuses to start (#8421).
