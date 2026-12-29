- **A person or a representative who signs in with HTTP Basic holds the scopes
  granted to them.** The `hold_scopes` grants of their `PERSON` were never read,
  so every query was refused with `403`, the one of who opened the record
  included. The `patient/` scopes of those grants now count, such as
  `patient/aql-*.s` for a query, and no other scope does. A person still reaches
  only their own record and a representative only the records of the people they
  represent, and neither holds a role or another operation through a grant.
