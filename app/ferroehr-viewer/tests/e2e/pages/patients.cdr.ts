// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, json, post, read, type Answer } from '../answer.ts';
import { APART, personsApart, type Person } from '../apart.ts';

/** One record as the CDR answers it: its id, creation, flags, subject id and namespace. */
type RecordRow = [string, string, boolean, boolean, string, string];

/** The invented records, newest first. */
export const records = () => read<{ columns: unknown[]; rows: RecordRow[] }>('patients.json');

/** The invented persons. */
export const persons = () => read<{ columns: unknown[]; rows: [Person][] }>('patient-persons.json');

/** The values of `parameters` under `key` and a place. */
const listed = (parameters: Record<string, string>, key: string) =>
    Object.entries(parameters)
        .filter(([name]) => new RegExp(`^${key}\\d+$`).test(name))
        .map(([name, value]) => ({ place: name.slice(key.length), value }));

/** The records the clauses of `q` keep. */
function kept(q: string, parameters: Record<string, string>): RecordRow[] {
    const ids = listed(parameters, 'e').map(({ value }) => value);
    const subjects = listed(parameters, 's').map(({ place, value }) => ({
        id: value,
        namespace: parameters[`n${place}`],
    }));
    // The records of a person who has two are answered by their subject alone, so the list stays as it is.
    const twins = Object.entries(APART).flatMap(([ehr, { created, queryable, subject, namespace }]): RecordRow[] =>
        created === undefined || subjects.length === 0 ? [] : [[ehr, created, queryable, true, subject, namespace]],
    );
    return [...records().rows, ...twins].filter(
        ([ehr, , , modifiable, id, namespace]) =>
            (ids.length === 0 || ids.includes(ehr)) &&
            (parameters.ehr === undefined || parameters.ehr === ehr) &&
            (parameters.subject === undefined || parameters.subject === id) &&
            (!q.includes('is_modifiable = false') || !modifiable) &&
            (subjects.length === 0 ||
                subjects.some((one) => one.id === id && (one.namespace === undefined || one.namespace === namespace))),
    );
}

/** The rows of `rows` the window of `q` takes, as the CDR pages them. */
function windowed<T>(q: string, rows: T[]): T[] {
    const [, limit, offset] = / LIMIT (\d+)(?: OFFSET (\d+))?$/.exec(q) ?? [];
    return limit === undefined ? rows : rows.slice(Number(offset ?? 0), Number(offset ?? 0) + Number(limit));
}

/** The persons the clauses of `q` keep: those that carry an identifier, or those a search finds. */
function people(q: string, parameters: Record<string, string>): [Person][] {
    const carried = listed(parameters, 'i').map(({ value }) => value);
    const part = parameters.name0?.replaceAll('*', '').toLowerCase();
    // The invented persons hold their name and their dates beside each other, never in a cluster.
    if (q.includes('/items/items/')) {
        const alone = q.replaceAll(/ AND \(.*\)/g, '');
        if (alone.includes('/items/items/')) return [];
    }
    const apart = personsApart(carried).map((person): [Person] => [person]);
    return [...persons().rows, ...apart].filter(([{ identities, details }]) => {
        const name = identities[0]?.details.items[0]?.value.value ?? '';
        const born = details.items.find((item) => item.archetype_node_id === 'id4')?.value.value;
        return (
            (carried.length === 0 || details.items.some(({ value }) => value.id && carried.includes(value.id))) &&
            (part === undefined || name.toLowerCase().includes(part)) &&
            (parameters.born === undefined || parameters.born === born)
        );
    });
}

/** Whether `q` asks for the persons of the patient list, which the party list never asks in these words. */
export const asksForPatients = (q: string) =>
    q.startsWith('SELECT p FROM PERSON p WHERE ') && (q.includes(' matches {$i0') || q.endsWith(' LIMIT 51'));

/** The patient list and its search, and a new EHR. */
export const answers: Answer[] = [
    aql(
        'of the records with the subject each names',
        (q) => q.startsWith('SELECT e/ehr_id/value, e/time_created/value, '),
        ({ aql: asked }) =>
            json({
                columns: records().columns,
                rows: windowed(asked?.q ?? '', kept(asked?.q ?? '', asked?.parameters ?? {})),
            }),
    ),
    // The count of every record is the overview's too, whose file answers it.
    aql(
        'of the count of the records a search or a filter keeps',
        (q) => q.startsWith('SELECT COUNT(e/ehr_id/value) FROM EHR e WHERE ') && !q.includes('$since'),
        ({ aql: asked }) =>
            json({ columns: [{ name: '#0' }], rows: [[kept(asked?.q ?? '', asked?.parameters ?? {}).length]] }),
    ),
    aql('of the persons of the patient list', asksForPatients, ({ aql: asked }) =>
        json({
            columns: persons().columns,
            rows: windowed(asked?.q ?? '', people(asked?.q ?? '', asked?.parameters ?? {})),
        }),
    ),
    post('openehr/v1/ehr', fixture('ehr-created.json', 201)),
];
