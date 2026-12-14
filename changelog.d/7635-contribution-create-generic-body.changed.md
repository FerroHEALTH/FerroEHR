- `openehr-its`: the generated `contribution_create` of the EHR and the
  demographic client takes a `NewContribution<V>` over any serializable
  version data, with `Versionable` still the default, so a client can send
  compositions it holds as canonical JSON (`NewContribution<Box<RawValue>>`)
  without decoding and re-encoding them. The request body is byte-identical.
