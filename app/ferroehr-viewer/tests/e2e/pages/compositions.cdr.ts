// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, json, read, type Answer } from '../answer.ts';
import { isArchived } from '../archived.ts';

type Parameters = Record<string, string>;

type Party = { _type: string; name?: string };

/** A row: the version id, its state, the name, the template, the composer and the start. */
type Row = [string, string, string | null, string | null, Party, string];

/**
 * The invented compositions a query's parameters keep: a part of the name, the templates and the
 * composers; none of an archived record.
 */
function kept(parameters: Parameters, text: string) {
    const set = read<{ columns: unknown[]; rows: Row[] }>('record-compositions.json');
    const chosen = (key: string) =>
        Object.entries(parameters)
            .filter(([name]) => new RegExp(`^${key}\\d+$`).test(name))
            .map(([, value]) => value);
    const [templates, composers] = [chosen('template'), chosen('composer')];
    const patient = text.includes('NOT EXISTS c/composer/name');
    const part = (parameters.name ?? '').replaceAll('*', '').toLowerCase();
    const rows = set.rows.filter(
        ([, , name, template, composer]) =>
            !isArchived(parameters.ehr_id) &&
            (name ?? '').toLowerCase().includes(part) &&
            (templates.length === 0 || templates.includes(template ?? '')) &&
            ((composers.length === 0 && !patient) ||
                composers.includes(composer.name ?? '') ||
                (patient && composer._type === 'PARTY_SELF')),
    );
    return { set: { columns: set.columns, rows }, narrowed: rows.length < set.rows.length };
}

/** A record's composition list, its count, and the templates and composers it narrows by. */
export const answers: Answer[] = [
    aql(
        'of the compositions of a record',
        (q) =>
            q.startsWith(
                'SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, c/name/value, c/archetype_details',
            ),
        ({ aql: query }) => json(kept(query?.parameters ?? {}, query?.q ?? '').set),
    ),
    aql(
        'of the count of a record',
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && q.includes('$ehr_id'),
        ({ aql: query }) => {
            const { set, narrowed } = kept(query?.parameters ?? {}, query?.q ?? '');
            return narrowed
                ? json({ columns: [{ name: 'count' }], rows: [[set.rows.length]] })
                : fixture('count-record-compositions.json');
        },
    ),
    aql(
        'of the templates of a record',
        (q) => q.startsWith('SELECT DISTINCT c/archetype_details'),
        fixture('record-templates.json'),
    ),
    aql(
        'of the composers of a record',
        (q) => q.startsWith('SELECT DISTINCT c/composer'),
        fixture('record-composers.json'),
    ),
];
