// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The invented records AQL leaves out of every list, or whose person has no name to show, each with
// the subject its status names and that subject's person. No specification governs the stub: our own
// test design.

import { ARCHIVED_EHR, ARCHIVED_SINCE, ARCHIVED_UNLISTED_EHR } from './archived.ts';

/** One invented person, as much of it as the stub reads. */
export type Person = {
    uid: { value: string };
    identities: { name: { value: string }; details: { items: { value: { value: string } }[] } }[];
    details: { items: { archetype_node_id: string; value: { value?: string; id?: string; issuer?: string } }[] };
};

/** What the status of one record says, with the person its subject is. */
type Apart = {
    subject: string;
    namespace: string;
    queryable: boolean;
    /** The value of the header that says what holds of the whole record. */
    notices?: string;
    person?: {
        identities: [string, string[]][];
        born?: string;
        sex?: string;
        /** A subject id of another record the person also has, as after a merge. */
        also?: string;
    };
    /** When the EHR was created, of a record AQL answers by its subject. */
    created?: string;
    /** The other record of the person, which the look-up by a pseudonym names. */
    related?: string;
};

/** An invented record that was joined with another patient's, and whose documents nobody has decided on. */
export const UNDONE_EHR = 'd9b37c10-5e2a-4f64-8c1b-7a0e3f925d18';

/** Two invented records of one patient, as after a merge in the patient index. The first holds a change its newest version lacks. */
export const TWIN_EHRS = ['6a0f3c81-92d4-4e7b-b5c6-1d8e2f9a3301', 'b7e4d215-0c6a-4983-a1f2-5e3b9c8d3302'] as const;

/** An invented record of a patient for whom another record is in doubt. */
export const IN_DOUBT_EHR = '9c1d7e42-5a80-4f36-8b2e-71f0c4d95504';

/** An invented record whose subject is a pseudonym, and the archived one its patient also has. */
export const PSEUDONYM_EHR = '3f8e6d05-47b1-4c29-9e7a-d2c5b6a83303';

const archived: Omit<Apart, 'subject'> = {
    namespace: 'example.mrn',
    queryable: true,
    notices: `archived=${ARCHIVED_SINCE}`,
    person: { identities: [['Legal name', ['Quinn Archive']]], born: '1949-05-17', sex: 'Female' },
};

/** Invented records by what they hold of allergies: statements alone, statements beside allergies, and nothing. */
export const STATED_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b01';
export const BESIDE_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b02';
export const SILENT_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b03';

/** The records, by EHR id. */
export const APART: Record<string, Apart> = {
    [ARCHIVED_EHR]: { subject: 'SYN-000-7711', ...archived },
    [ARCHIVED_UNLISTED_EHR]: { subject: 'SYN-000-7722', ...archived },
    [UNDONE_EHR]: {
        subject: 'SYN-000-5118',
        namespace: 'example.mrn',
        queryable: true,
        notices: 'undone-merge=2026-12-14T11:05:00Z',
        person: { identities: [['Legal name', ['Sasha Joined']]], born: '1971-08-22', sex: 'Male' },
    },
    [IN_DOUBT_EHR]: {
        subject: 'SYN-000-5504',
        namespace: 'example.mrn',
        queryable: true,
        notices: 'record-in-doubt=2026-12-14',
        person: { identities: [['Legal name', ['Robin Doubt']]], born: '1964-03-09', sex: 'Female' },
    },
    [TWIN_EHRS[0]]: {
        subject: 'SYN-000-3301',
        namespace: 'example.mrn',
        queryable: true,
        created: '2026-11-03T10:15:00Z',
        person: {
            identities: [['Legal name', ['Robin Twofold-van der Voorbeeldstraten']]],
            born: '1964-02-11',
            sex: 'Female',
            also: 'SYN-000-3302',
        },
    },
    // The person above is this one's subject too, so it names none of its own.
    [TWIN_EHRS[1]]: {
        subject: 'SYN-000-3302',
        namespace: 'example.mrn',
        queryable: true,
        created: '2024-05-21T08:40:00Z',
    },
    [PSEUDONYM_EHR]: {
        subject: 'c5a1f0de-6b27-4d38-8a94-0e7b1c2d3303',
        namespace: 'urn:oid:2.999.7.1',
        queryable: true,
        related: ARCHIVED_UNLISTED_EHR,
        person: { identities: [['Legal name', ['Alex Pseudonym']]], born: '1990-06-05', sex: 'Male' },
    },
    [STATED_EHR]: { subject: 'SYN-000-5b01', namespace: 'example.mrn', queryable: true },
    [BESIDE_EHR]: { subject: 'SYN-000-5b02', namespace: 'example.mrn', queryable: true },
    [SILENT_EHR]: { subject: 'SYN-000-5b03', namespace: 'example.mrn', queryable: true },
    // A record that is not queryable.
    'f61a7d09-8e2b-4a3c-9d4f-1b6c0e8a5520': {
        subject: 'SYN-000-6630',
        namespace: 'example.mrn',
        queryable: false,
        person: {
            identities: [['Legal name', ['Maximiliane-Charlotte van den Bergh-Oosterhuis de la Fontaine-Example']]],
            born: '1948-09-30',
            sex: 'Male',
        },
    },
    // A person of several names and no legal one, and one whose name is held in parts.
    '5b1d7e34-2c90-4a6e-8f13-c7d0a94e2615': {
        subject: 'SYN-000-2615',
        namespace: 'example.mrn',
        queryable: true,
        person: {
            identities: [
                ['Birth name', ['Kim Example']],
                ['Stage name', ['Kim Sample']],
            ],
        },
    },
    '9c4f0a28-71be-4d53-b6a9-02e8d5f71b37': {
        subject: 'SYN-000-1b37',
        namespace: 'example.mrn',
        queryable: true,
        person: { identities: [['Legal name', ['Kim', 'Example']]] },
    },
};

/** A `DV_TEXT`. */
const text = (value: string) => ({ _type: 'DV_TEXT', value });

/** An `ELEMENT` of the node `node`. */
const element = <T extends object>(node: string, value: T, name: object = text(node)) => ({
    _type: 'ELEMENT',
    name,
    archetype_node_id: node,
    value,
});

/** The name of an element that declares its identifier as the subject of a record. */
const recordSubject = {
    _type: 'DV_CODED_TEXT',
    value: 'Record subject',
    defining_code: {
        _type: 'CODE_PHRASE',
        terminology_id: { _type: 'TERMINOLOGY_ID', value: 'openehr_access' },
        code_string: 'record_subject',
    },
};

/** An `ITEM_TREE` of the node `node`. */
const tree = <T>(node: string, items: T[]) => ({
    _type: 'ITEM_TREE',
    name: text('Tree'),
    archetype_node_id: node,
    items,
});

/** The persons of these records that carry one of the identifiers `ids`. */
export function personsApart(ids: string[]): Person[] {
    return Object.values(APART).flatMap(({ subject, namespace, person }, index) =>
        person === undefined || !ids.some((id) => id === subject || id === person.also)
            ? []
            : [
                  {
                      _type: 'PERSON',
                      name: text('Patient'),
                      archetype_node_id: 'openEHR-DEMOGRAPHIC-PERSON.patient.v3',
                      uid: {
                          _type: 'OBJECT_VERSION_ID',
                          value: `5e00dd00-0000-7000-8000-0000000001${String(index).padStart(2, '0')}::synthetic.cdr::1`,
                      },
                      identities: person.identities.map(([purpose, names]) => ({
                          _type: 'PARTY_IDENTITY',
                          name: text(purpose),
                          archetype_node_id: 'id6',
                          details: tree(
                              'id7',
                              // The archetype puts a name in full at `id8`; parts stand elsewhere.
                              names.map((name) => element(names.length === 1 ? 'id8' : 'id9', text(name))),
                          ),
                      })),
                      details: tree('id2', [
                          ...(person.born ? [element('id4', { _type: 'DV_DATE', value: person.born })] : []),
                          ...(person.sex ? [element('id5', text(person.sex))] : []),
                          element('id36', { _type: 'DV_IDENTIFIER', issuer: namespace, id: subject }, recordSubject),
                          ...(person.also
                              ? [
                                    element(
                                        'id36',
                                        { _type: 'DV_IDENTIFIER', issuer: namespace, id: person.also },
                                        recordSubject,
                                    ),
                                ]
                              : []),
                      ]),
                  },
              ],
    );
}
