- `openehr-lang` refuses a BMM schema that defines a class under a type name
  with an empty generic parameter, such as `Interval<,Time>`, with the typed
  `PBmmReadError::EmptyGenericParameter`. In the BMM 2 and the BMM 3 model such
  a name conforms to no type; the two models answered differently before.
