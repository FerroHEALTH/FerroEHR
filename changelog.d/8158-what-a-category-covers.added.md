- The CDR says what a category of data covers. `GET
  {extensions}/access/categories` answers the category map in force with the
  stored templates each category covers, and `POST
  {extensions}/ehr/{ehr_id}/ehr_access/coverage` counts the compositions of a
  record an access directive's data scopes cover, before it is written.
- A write of a record's `EHR_ACCESS` names each directive on a category that
  covers nothing now, in a `covers-nothing` header.
