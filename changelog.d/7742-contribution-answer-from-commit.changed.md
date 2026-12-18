- A CONTRIBUTION commit under `Prefer: return=representation` builds its answer
  from what the commit wrote, its uid, its audit as stored and an `OBJECT_REF`
  of each version, and no longer reads the stored CONTRIBUTION back: the two
  round trips and two connection checkouts of that read are gone, and the body
  is byte for byte what the CONTRIBUTION read serves. A CONTRIBUTION that
  attests a version, re-sends one unchanged, deletes an object or is committed
  by a person under an access delay still reads its answer back.
