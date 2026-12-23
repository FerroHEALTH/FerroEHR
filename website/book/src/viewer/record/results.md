# Results

The **Results** tab at `/patients/{ehr_id}/results` reads every analyte of
the record's laboratory results
(`openEHR-EHR-CLUSTER.laboratory_test_analyte.v1` inside
`openEHR-EHR-OBSERVATION.laboratory_test_result.v1`), newest first, with one
AQL query. The analytes are listed with their latest value and flag; pick one
to see its results over time with the upper end of its normal range as a
dashed line, and a table of each result with its time, value, flag and
receiving laboratory. Units are written by their UCUM print symbol, as on the
Summary. The flag is the normal status the value carries or,
when it carries none, its place against the normal range it carries
(RM 1.2.0 `DV_ORDERED.normal_range`). Each result's time opens the
composition that holds it.

![A record's laboratory results, with C-reactive protein over time against its reference range](../img/record-results.png)

[The same page in the dark theme](../img/record-results-dark.png)

![A record's potassium results](../img/record-results-potassium.png)

[The same page in the dark theme](../img/record-results-potassium-dark.png)
