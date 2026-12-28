- The access record of a read or a commit costs the database less to write.
  When everything the record names is stored already, as it is for an access to
  a record this server wrote about before, one short statement writes it. The
  record, its checks and the rule that it is durable before the answer stay as
  they were.
