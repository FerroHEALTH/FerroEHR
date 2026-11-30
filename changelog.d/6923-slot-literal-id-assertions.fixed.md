- Composition validation now evaluates every include and exclude assertion of
  an archetype slot. A slot that lists literal archetype ids admits exactly
  those ids, where before its include list was dropped and every archetype was
  accepted, and a literal-id exclude now refuses its archetype. A template
  whose slot carries an assertion the validator cannot evaluate is refused at
  upload.
