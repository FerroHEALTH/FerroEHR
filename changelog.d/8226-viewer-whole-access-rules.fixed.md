- **The viewer shows an access rule whole.** The **Access** tab of a record
  left out a directive's operations, exceptions, origins and recorded period, in
  6.0.0-rc13 to rc15, so a restriction could read as wider than it is. The CDR
  always decided by the whole directive. The tab, its edit form and the access
  policy's pages now write whom a rule names, the operations, the data, the
  purposes and the period it covers, and its exceptions, and name what they do
  not draw. A policy that requires no purpose of use says that an access may
  leave it out (#8226).
