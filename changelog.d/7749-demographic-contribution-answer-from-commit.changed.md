- A demographic CONTRIBUTION commit builds its answer from what the commit
  wrote, its uid, its audit as stored and an `OBJECT_REF` of each party or
  relationship version, and no longer reads the stored CONTRIBUTION back: the
  two round trips of that read are gone, and the body is byte for byte what
  the demographic CONTRIBUTION read serves. A CONTRIBUTION that attests a
  version, re-sends one unchanged or is committed by a person under an access
  delay still reads its answer back.
