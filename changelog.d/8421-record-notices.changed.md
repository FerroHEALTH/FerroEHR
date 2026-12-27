- **The answer that opens a record says what holds of the whole of it.** `GET
  /ehr/{ehr_id}` and `GET /ehr/{ehr_id}/ehr_status` carry `ferroehr-notices:
  archived=<since>, undone-merge=<since>`: the record is archived, and a merge of its
  patient was undone while nobody has decided whose the documents written meanwhile
  are. The header is absent when neither holds. Body, path and statuses are those of
  ITS-REST (#8421).
- **`GET {extensions}/ehr/{ehr_id}/subject` is gone.** `EHR_STATUS` names the subject
  and both flags. AQL answers the name, the date of birth and the sex: `SELECT p FROM
  PERSON p WHERE p/details/items/value/id = $subject_id AND
  p/details/items/value/issuer = $subject_namespace`, or `p/uid/value LIKE …` when the
  subject is the `PERSON`'s own id. Two persons in the answer name nobody. The `Link`
  headers of `GET /ehr?subject_id=…&subject_namespace=…` name the other records of the
  person. The key `legal_purposes` of `[authz.party_binding.patient]` served that
  endpoint alone and is gone: remove it from a configuration that sets it, or the server
  refuses to start (#8421).
- **The viewer shows less in the head of a record.** It no longer names a patient whose
  `PERSON` is archived, nor the patient on a record they open themselves. A site with a
  patient template of its own loses the date of birth and the sex there, which the
  viewer reads in the shipped patient template alone. Of a person with several names it
  shows the one whose purpose is *legal*, *legal name* or *wettelijke naam*; another
  word of your own, which `legal_purposes` could hold, now gives "several names" (#8421).
