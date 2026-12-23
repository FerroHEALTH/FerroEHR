// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, json, read, type Answer } from '../answer.ts';

type Parameters = Record<string, string>;

/** The invented compositions a query's parameters keep: a part of the name, the templates and the composers. */
function kept(parameters: Parameters) {
    const set = read<{ columns: unknown[]; rows: (string | null)[][] }>('record-compositions.json');
    const chosen = (key: string) =>
        Object.entries(parameters)
            .filter(([name]) => new RegExp(`^${key}\\d+$`).test(name))
            .map(([, value]) => value);
    const [templates, composers] = [chosen('template'), chosen('composer')];
    const part = (parameters.name ?? '').replaceAll('*', '').toLowerCase();
    const rows = set.rows.filter(
        ([, name, template, composer]) =>
            (name ?? '').toLowerCase().includes(part) &&
            (templates.length === 0 || templates.includes(template ?? '')) &&
            (composers.length === 0 || composers.includes(composer ?? '')),
    );
    return { set: { columns: set.columns, rows }, narrowed: rows.length < set.rows.length };
}

/** A record's composition list, its count, and the templates and composers it narrows by. */
export const answers: Answer[] = [
    aql(
        'of the compositions of a record',
        (q) => q.startsWith('SELECT c/uid/value, c/name/value, c/archetype_details/template_id/value, c/composer/name'),
        ({ aql: query }) => json(kept(query?.parameters ?? {}).set),
    ),
    aql(
        'of the count of a record',
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && q.includes('$ehr_id') && !/ = \$template\b/.test(q),
        ({ aql: query }) => {
            const { set, narrowed } = kept(query?.parameters ?? {});
            return narrowed
                ? json({ columns: [{ name: 'count' }], rows: [[set.rows.length]] })
                : fixture('count-record-compositions.json');
        },
    ),
    aql(
        'of the templates of a record',
        (q) => q.startsWith('SELECT DISTINCT c/archetype_details'),
        () => {
            const held = read<{ columns: unknown[]; rows: string[][] }>('record-templates.json');
            // A kind the CDR stores a template of, so that the access form offers it with a count.
            return json({ ...held, rows: [...held.rows, ['Example vital signs.v1']] });
        },
    ),
    aql(
        'of the composers of a record',
        (q) => q.startsWith('SELECT DISTINCT c/composer'),
        fixture('record-composers.json'),
    ),
];
