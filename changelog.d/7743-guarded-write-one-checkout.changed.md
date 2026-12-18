- A clinical write whose guarded statement writes its own access-log entries
  (the audit store in the clinical database, #7557) no longer takes an audit
  connection it sends nothing on: a COMPOSITION, EHR_STATUS, FOLDER or
  CONTRIBUTION commit and an EHR create take one connection checkout in place
  of two. A write whose records need the audit pool takes its connection
  there when it needs it.
