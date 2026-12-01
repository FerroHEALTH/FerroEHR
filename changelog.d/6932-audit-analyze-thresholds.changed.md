- Autovacuum analyzes the append-only audit tables `access_log_entry`,
  `access_log_index` and `audit_event` only after 20,000 changed rows plus
  the default 10 %, and no longer samples `access_log_entry.content`, which
  no statement filters on as a column. A young store was analyzed again
  about once a minute under load. Migration `audit/0009` sets this and
  changes nothing in how or when an audit record is written, held or sealed.
