- `GET /admin/ehr-existence?ehr_id=…` (the parameter repeated, 1 to 100
  ids) tells the controller's privacy function whether each EHR exists, was
  physically deleted or is unknown. A restricted EHR answers `exists`, and a
  deleted one carries its `deleted_at` instant and its `audit_reference`, the
  request id of the deletion's access records; no answer names a restriction
  or carries record content. It needs the `__ferroehr.ehr_existence` scope,
  which the product scope does not reach, and the admin role under
  `[authz.rbac]`, reads no access directive, and every call is one access
  record. A physical delete now records the EHR's id, the instant and the
  request id in a deletion register.
