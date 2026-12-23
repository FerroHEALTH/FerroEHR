// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, put, read, remove, type Answer } from '../answer.ts';

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** Each saved version of a composition by its id, so a page that opens it again reads what was sent. */
const savedVersions = new Map<string, unknown>();

/** The id of the version after `replaces`, an `If-Match` value. */
function nextVersion(replaces: string): string {
    const [object, system, number] = replaces.replaceAll('"', '').split('::');
    return `${object}::${system}::${Number(number) + 1}`;
}

/** Each deleted version of a composition by its id, with the reason of its deletion. */
const deletedVersions = new Map<string, string>();

/** The latest version id of the composition `object`: the one a journey deleted or saved last, else the second. */
function latestVersion(object: string): string {
    const of = [...savedVersions.keys(), ...deletedVersions.keys()].filter((uid) => uid.startsWith(`${object}::`));
    const number = (uid: string) => Number(uid.split('::')[2]);
    return of.sort((one, other) => number(other) - number(one))[0] ?? `${object}::example.cdr::2`;
}

/** The version `uid` that deletes `preceding`: a `deleted` version holds no data (RM common, Logical Deletion). */
function deletion(uid: string, preceding: string, reason: string) {
    const version = read<{ commit_audit: object; data?: unknown }>('composition-version-2.json');
    const deleted = {
        _type: 'DV_CODED_TEXT',
        value: 'deleted',
        defining_code: {
            _type: 'CODE_PHRASE',
            terminology_id: { _type: 'TERMINOLOGY_ID', value: 'openehr' },
            code_string: '523',
        },
    };
    return {
        ...version,
        data: undefined,
        uid: { _type: 'OBJECT_VERSION_ID', value: uid },
        preceding_version_uid: { _type: 'OBJECT_VERSION_ID', value: preceding },
        lifecycle_state: deleted,
        commit_audit: {
            ...version.commit_audit,
            change_type: deleted,
            description: { _type: 'DV_TEXT', value: reason },
        },
    };
}

/** An invented composition in each format but canonical JSON, by its media type. */
const documents = new Map<string, string>([
    [
        'application/xml',
        '<composition archetype_node_id="openEHR-EHR-COMPOSITION.encounter.v1"><name><value>Vital signs</value></name></composition>',
    ],
    [
        'application/openehr.wt.flat+json',
        '{"vital_signs2/body_temperature/any_event:0/temperature|magnitude":37.2,"vital_signs2/body_temperature/any_event:0/temperature|units":"Cel","vital_signs2/composer|name":"Synthetic Clinician"}',
    ],
    [
        'application/openehr.wt.structured+json',
        '{"vital_signs":{"pulse":[{"rate":[{"|magnitude":104,"|units":"/min"}]}]}}',
    ],
]);

/** Whether `document`, in FLAT or canonical JSON, holds the refused magnitude. */
function refused(document: unknown): boolean {
    if (document === REFUSED_MAGNITUDE) return true;
    return typeof document === 'object' && document !== null && Object.values(document).some(refused);
}

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ accept }) => {
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // A saved version is what was sent, version 1 the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) => {
        const uid = parts[0] ?? '';
        const name = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
        const [object, system, number] = uid.split('::');
        const reason = deletedVersions.get(uid);
        if (reason !== undefined) {
            return json(deletion(uid, `${object}::${system}::${Number(number) - 1}`, reason));
        }
        const saved = savedVersions.get(uid);
        return saved === undefined ? fixture(name) : json({ ...read<object>(name), data: saved });
    }),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/([0-9a-f-]+)\/revision_history/, ({ parts }) => {
        const history = read<{ items: { version_id: { value: string } }[] }>('revision-history.json');
        // Each deletion a journey made is one more version, audited as its own.
        const deletions = [...deletedVersions]
            .filter(([uid]) => uid.startsWith(`${parts[0]}::`))
            .map(([uid, reason]) => ({
                version_id: { _type: 'OBJECT_VERSION_ID', value: uid },
                audits: [deletion(uid, uid, reason).commit_audit],
            }));
        return json({ ...history, items: [...history.items, ...deletions] });
    }),
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition/, (asked) =>
        refused(JSON.parse(asked.body))
            ? json({ message: 'the template refuses the composition' }, 422)
            : { status: 201, headers: { etag: `W/"${CREATED}"` } },
    ),
    put(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ body, ifMatch }) => {
        const document: unknown = JSON.parse(body);
        if (refused(document)) return json({ message: 'a newer version of the composition is saved' }, 412);
        const saved = nextVersion(ifMatch);
        savedVersions.set(saved, document);
        return { ...done, headers: { etag: `"${saved}"` } };
    }),
    // A deletion names the latest version; any other is a `409` whose ETag names the latest.
    remove(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/([^/]+)/, ({ parts, audit }) => {
        const uid = parts[0] ?? '';
        const latest = latestVersion(uid.split('::')[0] ?? '');
        if (uid !== latest) {
            return { ...json({ message: 'not the latest version' }, 409), headers: { etag: `"${latest}"` } };
        }
        const deleted = nextVersion(uid);
        deletedVersions.set(deleted, /description\.value="([^"]*)"/.exec(audit)?.[1] ?? '');
        return { ...done, headers: { etag: `"${deleted}"` } };
    }),
];
