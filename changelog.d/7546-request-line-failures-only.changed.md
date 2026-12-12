- The shipped console filter is
  `info,hyper=warn,tower=warn,h2=warn,ferrohealth_telemetry::request=warn`: a
  request writes its request-log line only when it is refused (`4xx`) or fails
  (`5xx`), and every other `info` line, the boot and readiness lines among
  them, is still written. A successful request's line cost about 0.086 ms of
  CPU per request in a journald container log path, about 2% of the host's CPU
  per request, while throughput and latency did not separate the filters. A
  `[telemetry]` table that names no `filter` keeps this default, as the
  quickstart compose files and the Helm chart do; `filter = "info"` writes a
  line for every request. The request duration histogram and the access
  record of every request are unchanged.
