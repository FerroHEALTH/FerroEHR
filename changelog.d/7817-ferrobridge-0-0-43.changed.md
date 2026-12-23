- The Helm chart runs FerroBRIDGE 0.0.43 in place of 0.0.36, pinned by tag and image-index digest. Two settings under `bridge.config` need your attention before you upgrade:
  - The FHIR packages the facade validates over are named at `bridge.config.facade.packages`. FerroBRIDGE no longer starts on `bridge.config.facade.summary.packages`, and the chart refuses that key and names its new place.
  - A configuration with `bridge.config.etl` needs `time_zone`, an IANA name such as `Europe/Amsterdam`. Make each OMOP database and its bridge schema again and load it again: earlier releases lost the concept of a record older than the vocabulary's entry for it ([FerroBRIDGE's release notes](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.43)).

  If you load OMOP from this stack, wait for FerroBRIDGE 0.0.44: 0.0.43 loads a result such as "< 5 mg/L" as exactly 5 on most routes, and counts none of them (FerroHEALTH/FerroBRIDGE#3027).
