# Problems and medication

The **Problems** tab lists every problem and diagnosis of the record
(`openEHR-EHR-EVALUATION.problem_diagnosis.v1`), newest first, with its code,
onset, severity and the composer who recorded it, under **Active**,
**Resolved** and **All**. A problem with a date of resolution is resolved.
The **Medication** tab lists every medication order
(`openEHR-EHR-INSTRUCTION.medication_order.v3`) with its dose and timing,
route, period and prescriber; an order whose stop has passed is stopped and
keeps its row. Each name opens the composition that holds it. On the
summary, the Problems and Medication cards show the active ones, a count
line such as "3 active, 5 resolved" and an **All** link to the tab.

![A record's active problems](../img/record-problems.png)

[The same page in the dark theme](../img/record-problems-dark.png)

![A record's resolved problems](../img/record-problems-resolved.png)

[The same page in the dark theme](../img/record-problems-resolved-dark.png)

![A record's medication](../img/record-medication.png)

[The same page in the dark theme](../img/record-medication-dark.png)
