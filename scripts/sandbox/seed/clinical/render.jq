# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Writes the compositions of one patient from the facts of clinical/patient-NN.json,
# one line each: a label, a tab and the COMPOSITION. `$today` is midnight UTC of
# the day the seed runs, in seconds. A day is a count of days from the run or a
# fixed `YYYY-MM-DD`; a time is UTC.
#
# The first three are what the directory names: a laboratory report (the
# medication list where there is none), the problem list and the patient summary.

def day($d): if ($d | type) == "number" then $today + $d * 86400 | strftime("%Y-%m-%d") else $d end;
def at($d; $time): day($d) + "T" + $time + ":00Z";

# ── data values ──
def text: {_type: "DV_TEXT", value: .};
def moment: {_type: "DV_DATE_TIME", value: .};
def coded($terminology; $code): {_type: "DV_CODED_TEXT", value: .,
  defining_code: {_type: "CODE_PHRASE", code_string: $code,
    terminology_id: {_type: "TERMINOLOGY_ID", value: $terminology}}};
def quantity($units): {_type: "DV_QUANTITY", magnitude: ., units: $units};
def within($low; $high): . as $q | $q + {normal_range: {_type: "DV_INTERVAL",
  lower: ($low | quantity($q.units)), upper: ($high | quantity($q.units)),
  lower_included: true, upper_included: true, lower_unbounded: false, upper_unbounded: false}};

# The at-code of a word the archetype defines; a word outside the list ends the run.
def local($codes): . as $word | $codes[$word] // error("no code for \($word)") | . as $code
  | $word | coded("local"; $code);

# ── structures ──
def node($type; $id; $name): {_type: $type, archetype_node_id: $id, name: ($name | text)};
def element($id; $name): . as $value | node("ELEMENT"; $id; $name) + {value: $value};
def tree($id; $name): . as $items | node("ITEM_TREE"; $id; $name) + {items: $items};
def root($type; $archetype; $name): node($type; $archetype; $name) + {archetype_details:
  {_type: "ARCHETYPED", archetype_id: {_type: "ARCHETYPE_ID", value: $archetype}, rm_version: "1.2.0"}};
def phrase($terminology): {_type: "CODE_PHRASE", code_string: .,
  terminology_id: {_type: "TERMINOLOGY_ID", value: $terminology}};
def entry($type; $archetype; $name): root($type; $archetype; $name) + {subject: {_type: "PARTY_SELF"},
  language: ("en" | phrase("ISO_639-1")), encoding: ("UTF-8" | phrase("IANA_character-sets"))};

# An observation of one event, `$ids` naming its HISTORY, EVENT and ITEM_TREE.
def observed($archetype; $name; $ids; $when): . as $items
  | entry("OBSERVATION"; $archetype; $name) + {data: (node("HISTORY"; $ids[0]; $ids[0]) + {
      origin: ($when | moment),
      events: [node("POINT_EVENT"; $ids[1]; "Any event") + {
        time: ($when | moment), data: ($items | tree($ids[2]; $ids[2]))}]})};

def composition($archetype; $name; $template; $when; $who; $setting):
  {"primary medical care": "228", "secondary medical care": "232", "emergency care": "227", "home": "225"} as $settings
  | . as $content | root("COMPOSITION"; $archetype; $name)
  | if $template then .archetype_details.template_id = {_type: "TEMPLATE_ID", value: $template} else . end
  | . + {language: ("en" | phrase("ISO_639-1")), territory: ("NL" | phrase("ISO_3166-1")),
      category: ("event" | coded("openehr"; "433")),
      composer: {_type: "PARTY_IDENTIFIED", name: $who},
      context: {_type: "EVENT_CONTEXT", start_time: ($when | moment),
        setting: ($setting | coded("openehr"; $settings[$setting] // error("no code for \($setting)")))},
      content: $content};

# ── entries ──
def problem: [
    (.name | text | element("at0002"; "Problem/Diagnosis name")),
    (if .onset then at(.onset; "00:00") | moment | element("at0077"; "Date/time of onset") else empty end),
    (if .severity then .severity | local({Mild: "at0047", Moderate: "at0048", Severe: "at0049"})
      | element("at0005"; "Severity") else empty end),
    (if .resolved then at(.resolved; "00:00") | moment | element("at0030"; "Date of abatement") else empty end),
    (root("CLUSTER"; "openEHR-EHR-CLUSTER.problem_qualifier.v1"; "Problem/Diagnosis qualifier") + {items: [
      (if .resolved then "Inactive" else "Active" end) | local({Active: "at0026", Inactive: "at0027"})
        | element("at0003"; "Active/Inactive?")]})
  ] | tree("at0001"; "structure") as $data
  | entry("EVALUATION"; "openEHR-EHR-EVALUATION.problem_diagnosis.v1"; "Problem/Diagnosis") + {data: $data};

def exclusion($id; $name): . as $statement
  | entry("EVALUATION"; "openEHR-EHR-EVALUATION.exclusion_global.v1"; "Exclusion - global") + {data:
      ([node("ELEMENT"; "at0002"; $name) + {name: ($name | coded("local"; $id)), value: ($statement | text)}]
        | tree("at0001"; "Tree"))};

# The patient summary takes one problem at most, so it points to the list that holds them all.
def absence: [text | element("at0002"; "Absence statement")] | tree("at0001"; "Tree") as $data
  | entry("EVALUATION"; "openEHR-EHR-EVALUATION.absence.v2"; "Absence of information") + {data: $data};

def allergy: [
    (.substance | text | element("at0002"; "Substance")),
    (.status | local({Suspected: "at0127", Likely: "at0064", Confirmed: "at0065"}) | element("at0063"; "Verification status")),
    (.criticality | local({Low: "at0102", High: "at0103"}) | element("at0101"; "Criticality")),
    ("Allergy" | text | element("at0058"; "Type")),
    (node("CLUSTER"; "at0009"; "Reaction") + {items: [
      (.reaction | text | element("at0011"; "Manifestation")),
      (.severity | local({Mild: "at0093", Moderate: "at0092", Severe: "at0090"}) | element("at0089"; "Severity"))]})
  ] | tree("at0001"; "Tree") as $data
  | entry("EVALUATION"; "openEHR-EHR-EVALUATION.adverse_reaction_risk.v1"; "Allergy Intolerance") + {data: $data};

def order: . as $m | ([
    ($m.name | text | element("at0070"; "Medication item")),
    ($m.route | text | element("at0091"; "Route")),
    ($m.dose | text | element("at0009"; "Overall directions description")),
    ($m.for | text | element("at0018"; "Clinical indication")),
    (node("CLUSTER"; "at0113"; "Order details") + {items: [
      at($m.since; "08:00") | moment | element("at0012"; "Order start date/time")]})
  ] | tree("at0002"; "Tree")) as $description
  | entry("INSTRUCTION"; "openEHR-EHR-INSTRUCTION.medication_order.v3"; "Medication order") + {
      narrative: ("\($m.name), \($m.dose)" | text),
      activities: [node("ACTIVITY"; "at0001"; "Order") + {
        action_archetype_id: "/openEHR-EHR-ACTION\\.medication\\.v1/", description: $description}]};

def statement($when): . as $m | entry("ACTION"; "openEHR-EHR-ACTION.medication.v1"; "Medication statement") + {
    time: ($when | moment),
    ism_transition: {_type: "ISM_TRANSITION", current_state: ("active" | coded("openehr"; "245")),
      careflow_step: ("Dose administered" | coded("local"; "at0006"))},
    description: ([$m.name | text | element("at0020"; "Medication item")] | tree("at0017"; "Tree"))};

def section($name): . as $items | root("SECTION"; "openEHR-EHR-SECTION.adhoc.v1"; $name) + {items: $items};

def analyte($name): root("CLUSTER"; "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"; "Laboratory analyte result") + {items: [
    ($name | text | element("at0024"; "Analyte name")), element("at0001"; "Analyte result")]};

def report($when): "openEHR-EHR-OBSERVATION.laboratory_test_result.v1" as $archetype
  | observed($archetype; "Laboratory test result"; ["at0001", "at0002", "at0003"]; $when);

# ── compositions ──
def vital_signs: . as $v | at(.day; .time) as $when | [
    (if $v.temperature then [$v.temperature | quantity("Cel") | element("at0004"; "Temperature")]
      | observed("openEHR-EHR-OBSERVATION.body_temperature.v2"; "Body temperature"; ["at0002", "at0003", "at0001"]; $when) else empty end),
    (if $v.systolic then [($v.systolic | quantity("mm[Hg]") | element("at0004"; "Systolic")),
        ($v.diastolic | quantity("mm[Hg]") | element("at0005"; "Diastolic"))]
      | observed("openEHR-EHR-OBSERVATION.blood_pressure.v2"; "Blood pressure"; ["at0001", "at0006", "at0003"]; $when) else empty end),
    (if $v.height then [$v.height | quantity("cm") | element("at0004"; "Height/Length")]
      | observed("openEHR-EHR-OBSERVATION.height.v2"; "Height/Length"; ["at0001", "at0002", "at0003"]; $when) else empty end),
    (if $v.weight then [$v.weight | quantity("kg") | element("at0004"; "Weight")]
      | observed("openEHR-EHR-OBSERVATION.body_weight.v2"; "Body weight"; ["at0002", "at0003", "at0001"]; $when) else empty end),
    (if $v.pulse then [$v.pulse | quantity("/min") | element("at0004"; "Rate")]
      | observed("openEHR-EHR-OBSERVATION.pulse.v2"; "Pulse/Heart beat"; ["at0002", "at0003", "at0001"]; $when) else empty end),
    (if $v.respiration then [$v.respiration | quantity("/min") | element("at0004"; "Rate")]
      | observed("openEHR-EHR-OBSERVATION.respiration.v2"; "Respiration"; ["at0001", "at0002", "at0003"]; $when) else empty end),
    (if $v.oxygen then [{_type: "DV_PROPORTION", numerator: $v.oxygen, denominator: 100, type: 2} | element("at0006"; "SpO₂")]
      | observed("openEHR-EHR-OBSERVATION.pulse_oximetry.v1"; "Pulse oximetry"; ["at0001", "at0002", "at0003"]; $when) else empty end)
  ] | composition("openEHR-EHR-COMPOSITION.encounter.v1"; "vital_signs2"; "Vital signs"; $when; $v.by; $v.setting);

# The liver panel of the laboratory template, with the reference range of an
# adult or, for a newborn, of the first days of life.
def liver_panel($newborn): . as $l | at(.day; .time) as $when
  | {ALT: ["u/L", 0, 45], AST: ["u/L", 0, 40], GGT: ["u/L", 0, 55], ALP: ["u/L", 40, 130],
     TBIL: ["umol/L", 0, (if $newborn then 200 else 17 end)],
     ALB: ["g/L", (if $newborn then 28 else 35 end), (if $newborn then 44 else 50 end)]} as $ranges
  | [[("Liver function panel" | text | element("at0005"; "Test name")),
      ($l.results | to_entries[] | $ranges[.key] as [$units, $low, $high]
        | .key as $name | .value | quantity($units) | within($low; $high) | analyte($name))] | report($when)]
  | composition("openEHR-EHR-COMPOSITION.report-result.v1"; "Generic lab test result example"; "Generic lab test result example simple";
      $when; $l.by; "secondary medical care");

def listed($archetype; $name; $template; $kept):
  composition($archetype; $name; $template; at($kept.day; $kept.time); $kept.by; "primary medical care");

def patient_summary: . as $p | .kept as $k | at($k.day; $k.time) as $when | [
    ([(if $p.medicines != [] then $p.medicines[0] | statement($when)
      else "No known medications" | exclusion("at0005"; "Global exclusion of medication use") end)] | section("Medication Summary")),
    ([(if $p.allergy then $p.allergy | allergy
      else "No known allergies" | exclusion("at0007"; "Global exclusion of adverse reactions") end)] | section("Allergies & Intolerances")),
    (["Kept in the problem list of this record" | absence] | section("Problem List")),
    (if $p.result then [[($p.result.test | text | element("at0005"; "Test name")),
        ($p.result.value | quantity($p.result.units) | within($p.result.low; $p.result.high) | analyte($p.result.test))]
      | report(at($p.result.day; "09:00"))] | section("Diagnostic Results") else empty end)
  ] | composition("openEHR-EHR-COMPOSITION.health_summary.v1"; "International Patient Summary"; "International Patient Summary";
      $when; $k.by; "primary medical care");

def letter: . as $l | [entry("EVALUATION"; "openEHR-EHR-EVALUATION.clinical_synopsis.v1"; "Clinical synopsis") + {data:
    ([$l.text | text | element("at0002"; "Synopsis")] | tree("at0001"; "List"))}]
  | composition("openEHR-EHR-COMPOSITION.encounter.v1"; $l.title; null; at($l.day; $l.time); $l.by; "secondary medical care");

. as $p
| (.newborn // false) as $newborn
| [.laboratory[] | liver_panel($newborn) | {label: "a laboratory report", body: .}] as $reports
| {label: "the medication list", body: ([.medicines[] | order]
    | listed("openEHR-EHR-COMPOSITION.medication_list.v1"; "Medicines list"; "Medicines list item R1"; $p.kept))} as $medicines
| {label: "the problem list", body: ([.problems[] | problem]
    | listed("openEHR-EHR-COMPOSITION.problem_list.v2"; "Problem/Diagnosis list"; "Problem/Diagnosis list item R1"; $p.kept))} as $problems
| {label: "the patient summary", body: patient_summary} as $summary
| (if $reports == [] then [$medicines, $problems, $summary]
   else [$reports[0], $problems, $summary, $medicines] + $reports[1:] end)
  + [.vital_signs[] | vital_signs | {label: "vital signs", body: .}]
  + [.letters[] | letter | {label: "a letter", body: .}]
| .[] | "\(.label)\t\(.body | tojson)"
