- **A patient's record has a place for a death.** The shipped
  `openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0` takes "Death data" in its `details`:
  whether the patient died, the date with or without a time, and who told of it, after
  the openEHR CKM archetype `person_death_data_iso`. A store of an earlier candidate
  gets it at its first boot: a stored definition whose text is exactly one an earlier
  release shipped is replaced by the present one, which only adds to it, and the log
  names it. A definition of your own is never touched. The same repairs the stores of
  `6.0.0-rc1` to `rc9`, which refused a patient with more than one name (#8399).
