- An EHR create writes its access record first and then commits in one
  statement that writes the EHR, its `EHR_STATUS` and `EHR_ACCESS` versions
  and its event together, judged on one read, so `POST /ehr` and
  `PUT /ehr/{ehr_id}` send 4 statements where they sent 11. Their answers
  stay as they were, the `409` for a taken id and for a subject another EHR
  holds included.
