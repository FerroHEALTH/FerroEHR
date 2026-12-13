- A canonical JSON read of a COMPOSITION, an EHR_STATUS, an EHR_ACCESS or a
  directory goes to a client that accepts gzip as the gzip member the store
  holds, under `Content-Encoding: gzip` and `Vary: Accept-Encoding`, with no
  compression on the request. This applies while `[server] compression` is on
  and the body reaches `compression_min_size`, the same rule the response
  compression follows; every other header and the inflated bytes are those of
  the uncoded read.
