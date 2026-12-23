- Uploading an ADL 1.4 operational template in the
  `http://schemas.openehr.org/v2` namespace whose ordinal or scale constraint
  writes `xsi:type="DV_ORDINAL"` or `"DV_SCALE"` on a `list` or
  `assumed_value`, or `xsi:type="DV_CODED_TEXT"` on its `symbol`, is refused
  with `400` naming the element, under both `spec_profile` values, as the
  pinned ITS-XML master schema requires (SPECPR-492). The v1 namespace keeps
  accepting that shape.
