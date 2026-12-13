- An AQL query that selects a whole composition or other whole version serves
  each one as the text the commit stored, where it parsed the text into a JSON
  value and wrote it back. The response is byte for byte the same; the parse and
  the write are gone from the query path.
