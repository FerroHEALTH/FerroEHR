- Two people who tag the same object at the same time both keep their tag. The
  viewer wrote back the whole list it had read, so the later save removed the
  other's tag. The tag list of one object now has an `ETag`, a `PUT` of it with
  `If-Match` answers `412` when the list changed since, and the viewer then
  reads the list again and sets its tag in the new one. A `PUT` without
  `If-Match` works as before.
