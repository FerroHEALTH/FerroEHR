- Two more operations of FerroEHR's own (#8418):
  - `GET /definition/template/adl1.4/{template_id}/adl2`: read the template with
    ITS-REST, `GET /definition/template/adl1.4/{template_id}` and
    `Accept: application/xml`, and convert it with the `openehr-adl` crate:
    `convert_opt_to_adl2(&openehr_its::opt14::from_xml(&xml)?, jiff::Timestamp::now())`.
    The viewer's ADL 2 view of an ADL 1.4 template does this.
  - `GET /demographic/versioned_party_relationship/{uid}`: its
    `/revision_history`, which stays, names every version with who committed it
    and when.
