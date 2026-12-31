// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use super::*;
use crate::multimedia::text::Base64Text;
use openehr_rm::v1_2::access::AsRm as _;
use serde_json::json;

fn store() -> BlobStore {
    BlobStore::in_memory("media")
}

/// A canonical DV_MULTIMEDIA node with `n` bytes of inline data.
fn multimedia(n: usize) -> Value {
    let payload = vec![0x42u8; n];
    json!({
        "_type": "DV_MULTIMEDIA",
        "media_type": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" },
            "code_string": "application/octet-stream"
        },
        "size": n,
        "data": b64().encode(&payload),
    })
}

fn wrap(node: Value) -> Value {
    json!({
        "_type": "COMPOSITION",
        "content": [ { "_type": "ELEMENT", "value": node } ]
    })
}

#[test]
fn below_threshold_is_untouched() {
    let s = store();
    let mut comp = wrap(multimedia(100));
    let before = comp.clone();
    let pending = plan_offload(&mut comp, 256, &s).unwrap();
    assert_eq!(pending, Vec::<Pending>::new());
    assert_eq!(comp, before, "small inline media must be byte-identical");
    assert!(!survey(&comp, 256, &s).unwrap().inline);
}

#[test]
fn above_threshold_offloads_and_honours_invariants() {
    let s = store();
    let raw = vec![0x42u8; 1000];
    let want = BlobKey::of(&raw);
    let want_ic = b64().encode(want.digest());
    let mut comp = wrap(multimedia(1000));
    assert!(survey(&comp, 256, &s).unwrap().inline);
    let pending = plan_offload(&mut comp, 256, &s).unwrap();

    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].key, want);
    assert_eq!(pending[0].size, 1000);
    assert_eq!(pending[0].data, Source::Text(b64().encode(&raw)));
    assert!(
        !survey(&comp, 256, &s).unwrap().inline,
        "nothing left to offload"
    );

    let node = comp.pointer("/content/0/value").unwrap();
    // data removed; uri present (is_external) → Not_empty holds.
    assert!(node.get("data").is_none());
    assert_eq!(
        node.pointer("/uri/value").unwrap().as_str().unwrap(),
        format!("s3://media/{want}")
    );
    assert_eq!(node.pointer("/uri/_type").unwrap(), "DV_URI");
    // integrity_check = base64(sha256 octets); algorithm coded SHA-256.
    assert_eq!(node.get("integrity_check").unwrap(), &json!(want_ic));
    assert_eq!(
        node.pointer("/integrity_check_algorithm/code_string")
            .unwrap(),
        SHA256_CODE
    );
    assert_eq!(
        node.pointer("/integrity_check_algorithm/terminology_id/value")
            .unwrap(),
        INTEGRITY_ALGORITHM_TERMINOLOGY_ID
    );
    // mandatory unencoded size = decoded length.
    assert_eq!(node.get("size").unwrap(), &json!(1000));
}

#[test]
fn a_large_value_decodes_window_by_window_to_the_same_bytes() {
    let raw: Vec<u8> = (0..200_000u32)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let text = b64().encode(&raw);
    let decoded: Vec<u8> = decoded_chunks(&text)
        .map(Result::unwrap)
        .flat_map(|chunk| chunk.to_vec())
        .collect();
    assert_eq!(decoded, raw);
    assert_eq!(decoded_len(&text), Some(raw.len()));
}

#[test]
fn data_that_is_not_base64_is_malformed() {
    let s = store();
    let mut node = multimedia(1000);
    node.as_object_mut()
        .unwrap()
        .insert("data".to_owned(), json!("not base64!"));
    let err = plan_offload(&mut wrap(node), 4, &s).unwrap_err();
    assert!(matches!(err, MultimediaError::Malformed(_)), "{err:?}");
}

#[test]
fn client_supplied_uri_is_passthrough() {
    let s = store();
    let mut node = multimedia(1000);
    node.as_object_mut().unwrap().insert(
        "uri".to_owned(),
        json!({ "_type": "DV_URI", "value": "https://pacs.example/img" }),
    );
    // Also drop inline data to model a pure external reference.
    node.as_object_mut().unwrap().remove("data");
    let mut comp = wrap(node);
    let before = comp.clone();
    let pending = plan_offload(&mut comp, 256, &s).unwrap();
    assert_eq!(pending, Vec::<Pending>::new());
    assert_eq!(
        comp, before,
        "client-managed external media stored verbatim"
    );
}

#[test]
fn thumbnail_is_offloaded_too() {
    let s = store();
    let mut node = multimedia(1000);
    node.as_object_mut()
        .unwrap()
        .insert("thumbnail".to_owned(), multimedia(500));
    let mut comp = wrap(node);
    let pending = plan_offload(&mut comp, 256, &s).unwrap();
    assert_eq!(pending.len(), 2, "both the media and its thumbnail offload");
}
#[test]
fn a_blob_two_values_reference_is_inlined_into_both() {
    let s = store();
    let raw = vec![0x42u8; 1000];
    let key = BlobKey::of(&raw);
    let mut comp = json!({
        "_type": "COMPOSITION",
        "content": [
            { "_type": "ELEMENT", "value": multimedia(1000) },
            { "_type": "ELEMENT", "value": multimedia(1000) }
        ]
    });
    plan_offload(&mut comp, 256, &s).unwrap();
    let fetched = BTreeMap::from([(key, b64().encode(&raw))]);
    apply_expand(&mut comp, fetched, &s);
    for at in ["/content/0/value/data", "/content/1/value/data"] {
        assert_eq!(
            comp.pointer(at).and_then(Value::as_str),
            Some(b64().encode(&raw).as_str())
        );
    }
}

/// A 1000-byte blob, its key, and a composition with it offloaded to `s`.
fn offloaded(s: &BlobStore) -> (Vec<u8>, BlobKey, Value) {
    let raw = vec![0x42u8; 1000];
    let key = BlobKey::of(&raw);
    let mut comp = wrap(multimedia(1000));
    plan_offload(&mut comp, 256, s).unwrap();
    (raw, key, comp)
}

#[test]
fn expand_round_trips_offloaded_value() {
    let s = store();
    let (raw, key, mut comp) = offloaded(&s);

    let keys = collect_expand_keys(&comp, &s);
    assert_eq!(keys, vec![(key, 1000)]);

    // The re-inlined data must decode back to the *original* blob bytes.
    let mut text = Base64Text::default();
    for chunk in raw.chunks(7) {
        text.push(chunk);
    }
    let data = text.finish();
    assert_eq!(data, b64().encode(&raw));
    let fetched = BTreeMap::from([(key, data.clone())]);
    apply_expand(&mut comp, fetched, &s);

    let node = comp.pointer("/content/0/value").unwrap();
    assert_eq!(node.get("data").unwrap(), &json!(data));
    // uri kept → expanded (both is_inline and is_external), spec-legal.
    assert!(node.get("uri").is_some());
}

#[test]
fn a_value_of_a_wrong_declared_size_is_expanded() {
    let s = store();
    let (raw, key, mut comp) = offloaded(&s);
    comp["content"][0]["value"]["size"] = json!(999);
    let data = b64().encode(&raw);
    apply_expand(&mut comp, BTreeMap::from([(key, data.clone())]), &s);
    let node = &comp["content"][0]["value"];
    assert_eq!(node["data"], json!(data));
    assert_eq!(node["size"], json!(999), "the record stays as it is stored");
}

#[test]
fn a_value_whose_blob_was_not_fetched_stays_as_it_is_stored() {
    let s = store();
    let (_, _, mut comp) = offloaded(&s);
    let before = comp.clone();
    apply_expand(&mut comp, BTreeMap::new(), &s);
    assert_eq!(comp, before);
}

#[test]
fn a_survey_tells_each_size_a_named_blob_is_declared_with() {
    let s = store();
    let (_, key, comp) = offloaded(&s);
    let mut other = comp.clone();
    other["content"][0]["value"]["size"] = json!(7);
    let both = json!({ "content": [comp["content"][0], other["content"][0], comp["content"][0]] });
    let found = survey(&both, 256, &s).unwrap();
    assert_eq!(found.named, [key]);
    assert_eq!(found.sizes, [(key, 7), (key, 1000)]);
}

#[test]
fn the_chunked_encoder_matches_the_one_shot_encoding_for_every_split() {
    let raw: Vec<u8> = (0..50u8).collect();
    for split in 1..8 {
        let mut text = Base64Text::default();
        for chunk in raw.chunks(split) {
            text.push(chunk);
        }
        assert_eq!(text.finish(), b64().encode(&raw), "split {split}");
    }
}

#[test]
fn referenced_keys_finds_our_blobs_only() {
    let s = store();
    let mut comp = wrap(multimedia(1000));
    plan_offload(&mut comp, 256, &s).unwrap();
    let keys = referenced_keys(&comp, &s);
    assert_eq!(keys.len(), 1);
}

/// The typed offload rewrites a COMPOSITION to the canonical value the
/// canonical rewrite gives, a thumbnail and a below-threshold value
/// included, and plans the same uploads.
#[test]
fn the_typed_offload_writes_what_the_canonical_one_writes() {
    let mut large = multimedia(64);
    large["thumbnail"] = multimedia(40);
    let element = |value: Value| {
        json!({ "_type": "ELEMENT", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "image" }, "value": value })
    };
    let canonical = json!({
        "_type": "ITEM_TREE", "archetype_node_id": "at0000",
        "name": { "_type": "DV_TEXT", "value": "tree" },
        "items": [element(large), element(multimedia(8))]
    });
    let mut typed: openehr_rm::prelude::ItemTree =
        openehr_its::json::from_canonical_value(&canonical).unwrap();
    let mut expected = canonical;
    let store = store();
    let planned = plan_offload(&mut expected, 16, &store).unwrap();
    let typed_planned =
        plan_offload_typed(typed.as_rm_mut(), 16, &store, &Spools::default()).unwrap();
    assert_eq!(openehr_its::json::to_canonical_value(&typed), expected);
    assert_eq!(typed_planned, planned);
    assert_eq!(planned.len(), 2);
    let left = survey_typed(typed.as_rm(), 16, &store, &Spools::default()).unwrap();
    assert!(!left.inline);
    assert_eq!(left.named, survey(&expected, 16, &store).unwrap().named);
    assert_eq!(left.named.len(), 2);
}

/// A tree of one `ELEMENT` holding `value`, canonical and typed.
fn tree(value: &Value) -> (Value, openehr_rm::prelude::ItemTree) {
    let canonical = json!({
        "_type": "ITEM_TREE", "archetype_node_id": "at0000",
        "name": { "_type": "DV_TEXT", "value": "tree" },
        "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "image" }, "value": value }]
    });
    let typed = openehr_its::json::from_canonical_value(&canonical).unwrap();
    (canonical, typed)
}

#[test]
fn an_image_sent_with_its_own_uri_is_externalized_whatever_its_size() {
    let s = store();
    let key = BlobKey::of(&[0x42u8; 8]);
    let mut value = multimedia(8);
    value["uri"] = json!({ "_type": "DV_URI", "value": s.uri_for(&key) });
    let (mut canonical, mut typed) = tree(&value);
    let found = survey(&canonical, 256, &s).unwrap();
    assert!(found.inline);
    assert_eq!(found.named, []);
    let spools = Spools::default();
    assert!(
        survey_typed(typed.as_rm(), 256, &s, &spools)
            .unwrap()
            .inline
    );
    let planned = plan_offload(&mut canonical, 256, &s).unwrap();
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].key, key);
    assert_eq!(
        plan_offload_typed(typed.as_rm_mut(), 256, &s, &spools).unwrap(),
        planned
    );
    assert_eq!(openehr_its::json::to_canonical_value(&typed), canonical);
    assert_eq!(canonical.pointer("/items/0/value/data"), None);
    assert_eq!(survey(&canonical, 256, &s).unwrap().named, [key]);
}

#[test]
fn an_image_beside_the_uri_of_another_is_refused() {
    let s = store();
    let mut value = multimedia(8);
    value["uri"] = json!({ "_type": "DV_URI", "value": s.uri_for(&BlobKey::of(b"another")) });
    let (mut canonical, mut typed) = tree(&value);
    assert!(matches!(
        plan_offload(&mut canonical, 256, &s),
        Err(MultimediaError::OtherImage { .. })
    ));
    assert!(matches!(
        plan_offload_typed(typed.as_rm_mut(), 256, &s, &Spools::default()),
        Err(MultimediaError::OtherImage { .. })
    ));
}
