- Nothing in the party store holds an identifier, a login or a record subject of a
  person whose `PERSON` was physically deleted. The Patient Identity Registry's own
  id of them stays, so the identity feed makes no `PERSON` for them again; one
  somebody registers is bound as before. The undoing of a merge with one of the two
  persons erased is applied. A commit on a party that comes while the party is being
  deleted is refused, where it could put the party back.
