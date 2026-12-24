// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, read, type Answer } from '../answer.ts';

/** A coded value of the access log. */
export function coded(terminology: string, code: string, value: string) {
    return {
        _type: 'DV_CODED_TEXT',
        value,
        defining_code: { terminology_id: { value: terminology }, code_string: code },
    };
}

/** The `access action` terms the invented log uses, by code. */
const LOG_ACTIONS: Record<string, [string, string]> = {
    R: ['HL7_AuditEventAction', 'read'],
    C: ['HL7_AuditEventAction', 'create'],
    U: ['HL7_AuditEventAction', 'update'],
};

/**
 * The invented accesses, newest first: hours before now, accessor (or `self` for the person),
 * accessor kind, role, action, the template reached (`EHR` for the whole record), outcome and an
 * exceptional ground.
 */
const ACCESSED: [number, string, string, string, string, string, string, string][] = [
    [2, 'Sam Example', 'person', 'Nurse, Ward 4', 'R', 'example.vital_signs.v1', 'granted', ''],
    [3, 'Sam Example', 'person', 'Nurse, Ward 4', 'C', 'example.vital_signs.v1', 'granted', ''],
    [4, 'City Lab', 'system', 'Laboratory interface', 'C', 'example.laboratory_results.v1', 'granted', ''],
    [
        15,
        'Dr Robin Test',
        'person',
        'Physician, Cardiology',
        'R',
        'example.medication_list.v1',
        'granted',
        'justification',
    ],
    [28, 'Dr Pat Example', 'person', 'Physician, Ward 4', 'U', 'example.admission_note.v1', 'granted', ''],
    [42, 'Dr Alex Mock', 'person', 'Physician, Emergency department', 'R', 'EHR', 'granted', 'emergency'],
    [44, 'Casey Demo', 'person', 'Administrative staff', 'R', 'EHR', 'refused', ''],
    [70, 'self', 'datasubject', '', 'R', 'ACCESS_LOG_RECORD', 'granted', ''],
];

/** The log page of the invented accesses, dated back from now so the window always holds them. */
export function accessLogPage(offset = 0, rows?: number) {
    const base = read<Record<string, unknown>>('access-log-entry.json');
    const now = Date.now();
    const entries = ACCESSED.map(([hours, who, kind, role, action, reached, outcome, ground], index) => {
        const [terminology, rubric] = LOG_ACTIONS[action] ?? ['HL7_AuditEventAction', 'read'];
        const subject = who === 'self';
        const item =
            reached === 'EHR' || reached === 'ACCESS_LOG_RECORD'
                ? { _type: 'ACCESSED_ITEM', rm_type: reached, was_delivered: outcome === 'granted' }
                : {
                      _type: 'ACCESSED_ITEM',
                      rm_type: 'COMPOSITION',
                      template_id: { _type: 'TEMPLATE_ID', value: reached },
                      was_delivered: true,
                  };
        return {
            ...base,
            uid: { _type: 'HIER_OBJECT_ID', value: `0193f1a2-7c1e-7b4a-9f00-${String(index).padStart(12, '0')}` },
            time_recorded: { _type: 'DV_DATE_TIME', value: new Date(now - hours * 3_600_000).toISOString() },
            action: coded(terminology, action, rubric),
            outcome: { _type: 'ACCESS_OUTCOME', result: coded('openehr_access', outcome, outcome) },
            accessor: {
                _type: 'ACCESSOR',
                kind: subject
                    ? coded('HL7_SecurityRoleType', 'datasubject', 'subject of care')
                    : coded('openehr_access', kind, kind),
                party: subject ? { _type: 'PARTY_SELF' } : { _type: 'PARTY_IDENTIFIED', name: who },
                ...(role ? { roles: [coded('local', 'role', role)] } : {}),
            },
            items: [item],
            authorisations: ground
                ? [{ _type: 'ACCESS_AUTHORISATION', kind: coded('openehr_access', ground, ground) }]
                : undefined,
        };
    });
    // A long period: the invented accesses over and over, each with an id of its own.
    const many = rows ?? entries.length;
    const listed = Array.from({ length: Math.ceil(many / entries.length) }, () => entries)
        .flat()
        .slice(0, many)
        .map((entry, index) => ({
            ...entry,
            // Each round lies before the one it repeats, so the whole stays newest first.
            time_recorded: {
                _type: 'DV_DATE_TIME',
                value: new Date(
                    Date.parse(entry.time_recorded.value) -
                        Math.floor((offset + index) / entries.length) * 72 * 3_600_000,
                ).toISOString(),
            },
            uid: {
                _type: 'HIER_OBJECT_ID',
                value: `0193f1a2-7c1e-7b4a-9f00-${String(offset + index).padStart(12, '0')}`,
            },
        }));
    return { offset, fetch: 1000, entries: listed };
}

/** A record's access log and one of its entries: the draft access log package's resource. */
export const answers: Answer[] = [
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/access_log/, ({ search }) => {
        // Everything the CDR holds is 1,012 accesses, one full part and a rest.
        const offset = Number(search.get('offset') ?? '0');
        if (search.has('from')) return json(accessLogPage());
        return json(accessLogPage(offset, offset === 0 ? 1000 : 12));
    }),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/access_log\/.+/, fixture('access-log-entry.json')),
];
