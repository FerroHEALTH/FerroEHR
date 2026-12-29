- An EHR Extract no longer brings back an EHR that was physically deleted from this
  repository: `POST {ext}/message/import` answers `409` for the id of an erased EHR,
  and `message/import-check` says so beforehand. The extract can be imported under
  another `ehr_id`.
