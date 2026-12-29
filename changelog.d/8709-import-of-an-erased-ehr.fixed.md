- The id of an EHR that was physically deleted from this repository stays taken:
  `POST {ext}/message/import` and `PUT /ehr/{ehr_id}` answer `409` for it, and
  `message/import-check` says so beforehand. An import brought the erased record back
  without a word before. The answer does not say that the EHR was erased; the server's
  log and the access log do.
