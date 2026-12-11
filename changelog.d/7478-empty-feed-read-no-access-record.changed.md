- A change-feed read (`GET /admin/outbox/{reader}`) that serves no event no
  longer writes an access record. It discloses no personal electronic health
  data, and Regulation (EU) 2025/327 Annex II 3.2 asks for a record of each
  access to such data. A read that serves an event writes its record as
  before, the caller's scope and grant are still checked on every read, and a
  refused read is still recorded.
