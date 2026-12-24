// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The care event of a new composition: its start and its setting, which the
//! page asks beside the template's fields (RM 1.2.0 `EVENT_CONTEXT`).

use openehr_sdt::flat::form::form_fields;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_term::codes::Setting;

use crate::views::form::Form;

/// The path of the start of the care event.
const START_TIME: &str = "/context/start_time";

/// The path of its setting.
const SETTING: &str = "/context/setting";

/// The care settings a composition of `wt` may name: those the template
/// lists, else every one of the openEHR `setting` group (RM 1.2.0
/// `EVENT_CONTEXT`, invariant `Setting_valid`).
pub(super) fn settings(wt: &WebTemplate) -> Vec<&'static str> {
    let listed: Vec<&str> = wt
        .tree
        .children
        .iter()
        .flat_map(|item| &item.children)
        .filter(|node| node.aql_path == SETTING)
        .flat_map(|node| &node.inputs)
        .flat_map(|input| &input.list)
        .map(|choice| choice.value.as_str())
        .collect();
    let codes = Setting::ALL.iter().map(|setting| setting.code());
    codes
        .filter(|code| listed.is_empty() || listed.contains(code))
        .collect()
}

impl Form {
    /// The form of a new composition of `wt`: [`Self::of`] without the start
    /// and the setting of the care event, which its page asks once.
    #[must_use]
    pub fn blank(wt: &WebTemplate) -> Self {
        let asked = [START_TIME, SETTING].map(|path| {
            let mut fields = form_fields(wt).into_iter();
            fields.find_map(|field| (field.node.aql_path == path).then_some(field.key))
        });
        let mut form = Self::of(wt);
        for group in &mut form.groups {
            group
                .fields
                .retain(|field| !asked.iter().flatten().any(|key| *key == field.key));
        }
        form.groups.retain(|group| !group.fields.is_empty());
        form
    }
}

#[cfg(test)]
mod tests {
    use openehr_sdt::flat::webtemplate::builder::build_web_template;
    use openehr_sdt::flat::webtemplate::model::{
        WebTemplate, WebTemplateCodedValue, WebTemplateInput, WebTemplateInputType, WebTemplateNode,
    };

    use super::{Form, SETTING};

    /// The CKM vital signs template of the corpus.
    fn vital_signs() -> WebTemplate {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/templates/ckm/vital-signs.opt");
        let text = std::fs::read_to_string(file).expect("the corpus holds the template");
        let opt = openehr_its::opt14::from_xml(&text).expect("an OPT");
        build_web_template(&opt).expect("a Web Template")
    }

    /// The node of the setting below `node`.
    fn setting(node: &mut WebTemplateNode) -> Option<&mut WebTemplateNode> {
        if node.aql_path == SETTING {
            return Some(node);
        }
        node.children.iter_mut().find_map(setting)
    }

    #[test]
    fn a_template_that_lists_no_setting_takes_each_of_the_group() {
        let form = Form::blank(&vital_signs());
        assert_eq!(form.settings.len(), 14);
        assert!(form.settings.contains(&"238"));
    }

    #[test]
    fn a_template_that_lists_a_setting_takes_that_one_and_asks_it_once() {
        let mut wt = vital_signs();
        let node = setting(&mut wt.tree).expect("the setting of the event");
        let mut input = WebTemplateInput::new(WebTemplateInputType::CodedText, Some("code"));
        input.list = vec![WebTemplateCodedValue::new("228", None)];
        node.inputs = vec![input];
        node.in_context = None;
        let is_setting = |form: &Form| form.fields().any(|field| field.key.ends_with("/setting"));
        assert!(is_setting(&Form::of(&wt)), "the template asks the setting");
        let form = Form::blank(&wt);
        assert_eq!(form.settings, ["228"]);
        assert!(!is_setting(&form), "the page asks it beside the fields");
    }
}
