Every `AuditEvent` the ITI-81 search serves carries its logical `id`, and `GET /fhir/r4/AuditEvent/{id}` reads that one record (FHIR R4 `read`), admin-only and recorded as a read of the log.
