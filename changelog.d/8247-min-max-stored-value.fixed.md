- AQL `MIN` and `MAX` over a date or time answer the value as it is stored,
  with its own precision and offset (QUERY AQL 1.1.0 §MIN, §MAX). They answered
  the instant the value was compared by, so `2024-05` came back with a day and
  a time nobody recorded. `MIN` and `MAX` of one text or date/time path in one
  `SELECT` answer too.
