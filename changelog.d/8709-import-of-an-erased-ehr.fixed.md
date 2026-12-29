- An EHR Extract no longer brings back an EHR that was physically deleted from this
  repository: `POST {ext}/message/import` answers `409` for its id, and
  `message/import-check` says so beforehand. `POST {ext}/message/import/{ehr_id}` answers
  `409` for an EHR that was created under that id since. The answer does not say that the
  EHR was erased; the server's log and the access log do.
