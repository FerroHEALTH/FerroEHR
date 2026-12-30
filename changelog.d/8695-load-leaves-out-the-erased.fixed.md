- `ferroehr load` leaves out every EHR, party and relationship that was physically
  deleted from this repository, with its images, and says how many it left out. An
  older dump put such a record back without a word before. `--bring-back <ID>` loads
  one on purpose, and the access log says so.
