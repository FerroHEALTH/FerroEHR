- Under `spec_profile = "development"`, uploading an ADL 1.4 operational
  template in the `http://schemas.openehr.org/v2` namespace whose ordinal or
  scale constraint writes `xsi:type="DV_ORDINAL"` or `"DV_SCALE"` on a `list`
  or `assumed_value`, or `xsi:type="DV_CODED_TEXT"` on its `symbol`, is
  refused with `400` naming the element, as the ITS-XML development schema
  requires (SPECPR-492). The `stable` profile and the v1 namespace keep
  accepting that shape.
