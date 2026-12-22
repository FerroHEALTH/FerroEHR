- **A direct `PUT` refuses the change types that belong to a CONTRIBUTION.**
  `252|synthesis|`, `816|restoration|` and `817|format conversion|` in the
  `openehr-audit-details` header now answer `400`, as `666|attestation|`
  already did (ITS-REST overview §"openehr-version and
  openehr-audit-details", SPECPR-305). Commit such a version through the
  CONTRIBUTION endpoint. `250|amendment|`, `251|modification|` and
  `253|unknown|` stay accepted.
