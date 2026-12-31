- `ferroehr dump` and `ferroehr load` keep what binds a record: a restriction of processing
  (GDPR Art. 18), a hold that keeps a result from the person (EHDS Art. 3(3)), an objection to
  research (GDPR Art. 21(6)), the start of its retention period and the holds from disposal. Until
  now they were lost, and the loaded record was open to every reader. An EHR of which a mark would
  not be in force after the load is reported and not stored
  ([#8828](https://github.com/FerroHEALTH/FerroEHR/issues/8828)).
- **An archive of 6.0.0-rc21 or an earlier candidate is refused**, because it does not say which
  records were bound. Dump the source again, or load it with `--marks-unknown` and set the marks
  again. Those candidates refuse an archive of this version
  ([#8828](https://github.com/FerroHEALTH/FerroEHR/issues/8828)).
