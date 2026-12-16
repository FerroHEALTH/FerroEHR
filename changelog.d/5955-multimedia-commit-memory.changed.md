- A canonical JSON COMPOSITION commit with offload on decodes its large
  `DV_MULTIMEDIA.data` as the request body streams in: the server keeps the
  decoded bytes for the upload and never holds the body and the base64 text of
  its blob together. Validation, refusals and the stored record are the same
  as before; a refusal still names its position in the body as sent.
  `[record.multimedia] part_concurrency` now defaults to 2 (was 4): each part
  in flight is held in memory, so raise it for upload throughput and lower it
  for memory.
