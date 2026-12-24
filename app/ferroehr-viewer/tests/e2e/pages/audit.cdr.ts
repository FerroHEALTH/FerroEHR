// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, post, type Answer } from '../answer.ts';

/**
 * The invented audit records, newest first: minutes before now, principal, ITS-REST operation,
 * action, outcome, the subject id the record names, if any, and the namespace that issued it when it
 * is not the one of the patient list.
 */
const AUDITED: [number, string, string, string, string, string | null, string?][] = [
    [3, 'sam@acme.example', 'ehr_status_update', 'U', '0', 'SYN-000-4821'],
    [4, 'sam@acme.example', 'composition_get', 'R', '0', 'SYN-000-4821'],
    [9, 'svc-lab-interface', 'composition_create', 'C', '0', 'SYN-000-1177'],
    [16, 'casey@acme.example', 'ehr_get', 'R', '4', 'SYN-000-9034'],
    [22, 'svc-ferrotask', 'query_aql_post', 'E', '0', null],
    [
        25,
        'maximiliane.vandenbergh-oosterhuis@regional-hospital-group.acme.example',
        'composition_update',
        'U',
        '0',
        'SYN-000-5520',
    ],
    [31, 'sam@acme.example', 'ehr_status_get', 'R', '0', 'SYN-000-1177'],
    [35, 'svc-lab-interface', 'composition_get', 'R', '0', 'SYN-000-4821', 'urn:oid:2.999.7.2'],
    [40, 'unknown-client', 'ehr_get', 'R', '8', null],
    [52, 'svc-lab-interface', 'composition_create', 'C', '0', 'SYN-000-9034'],
    [64, 'casey@acme.example', 'directory_get', 'R', '0', 'SYN-000-5520'],
    [
        75,
        'svc-regional-laboratory-results-interface-production@integration.acme-hospital.example',
        'composition_create',
        'C',
        '0',
        'SYN-000-1177',
    ],
];

/** The patient entity's subject as the CDR writes it: a namespace that is no URI goes in a detail. */
const named = (value: string, system?: string) =>
    system
        ? { what: { identifier: { system, value } } }
        : { what: { identifier: { value } }, detail: [{ type: 'namespace', valueString: 'example.mrn' }] };

/** A searchset of the invented audit records the search's `outcome`, `action` and `agent` keep. */
function auditBundle(search: URLSearchParams) {
    const outcomes = search.get('outcome')?.split(',');
    const action = search.get('action');
    const agent = search.get('agent');
    // A namespace that is no URI is in a detail, so the token of such a record names no system.
    const patient = search.get('patient.identifier');
    const now = Date.now();
    const entry = AUDITED.filter(
        ([, who, , act, outcome, subject, namespace]) =>
            (!patient || `${namespace ?? ''}|${subject}` === patient) &&
            (!outcomes || outcomes.includes(outcome)) &&
            (!action || act === action) &&
            (!agent || who === agent),
    ).map(([minutes, who, operation, act, outcome, subject, namespace], index) => ({
        resource: {
            resourceType: 'AuditEvent',
            id: `access-log-${4711 - index}`,
            type: { system: 'http://terminology.hl7.org/CodeSystem/audit-event-type', code: 'rest' },
            subtype: [{ system: 'urn:openehr:its-rest:operation', code: operation }],
            action: act,
            recorded: new Date(now - minutes * 60_000).toISOString(),
            outcome,
            agent: [{ who: { display: who }, requestor: true }],
            source: { observer: { display: 'cdr.example.org' } },
            entity: [
                {
                    type: { code: 'XrequestId' },
                    what: { identifier: { value: `req-${(0x6d02b7e1 - index * 7919).toString(16)}` } },
                },
                ...(subject
                    ? [
                          {
                              type: { code: '1' },
                              role: { code: '1' },
                              ...named(subject, namespace),
                          },
                      ]
                    : []),
            ],
        },
    }));
    return { resourceType: 'Bundle', type: 'searchset', total: entry.length, entry };
}

/** The ITI-81 search of the audit trail, and FHIR's search by `POST` for the trail of one patient. */
export const answers: Answer[] = [
    post('fhir/r4/AuditEvent/_search', ({ body }) => ({
        ...json(auditBundle(new URLSearchParams(body))),
        type: 'application/fhir+json',
    })),
    get('fhir/r4/AuditEvent', ({ search }) => ({ ...json(auditBundle(search)), type: 'application/fhir+json' })),
];
