- `GET /ferroehr/rest/extensions/v1/demographic/party_relationship/{uid}`
  (#8418). The revision history of the relationship,
  `GET /demographic/versioned_party_relationship/{uid}/revision_history`, names
  its versions, the current one last, and
  `GET /demographic/versioned_party_relationship/{uid}/version/{version_uid}`
  answers each as canonical JSON, under the same access decision and with the
  same access-log entries. The `Location` of a create and of an update of a
  relationship is now that address of the version it wrote.
