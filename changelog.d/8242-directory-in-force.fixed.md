- `GET /ehr/{ehr_id}/directory?version_at_time=` answers the directory that was
  in force at that time, also when it was deleted later and another one was
  created (ITS-REST 1.1.0 `directory_get_at_time`). It answered `404`.
