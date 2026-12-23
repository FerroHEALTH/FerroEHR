// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { BuildPoint, Built } from '@/types/view';

/** What a built query returns. */
export type Shape = 'points' | 'compositions' | 'count' | 'ehrs';

/** The comparisons a condition makes (AQL 1.1.0, WHERE). */
export const OPERATORS = ['=', '!=', '>', '>=', '<', '<='] as const;

/** One comparison. */
export type Operator = (typeof OPERATORS)[number];

/** A condition on a data point: the point by its key, the comparison, the value and its unit. */
export type Condition = { key: string; op: Operator; value: string; unit: string };

/** Conditions that hold together inside the others: all of them, or any one. */
export type Group = { all: boolean; conditions: Condition[] };

/** What a magnitude's column name takes for the column of its bound (`DV_QUANTIFIED.magnitude_status`). */
export const BOUND = '_bound';

/** What it takes for the column of its unit, where the template allows several. */
export const UNIT = '_unit';

/** The order of the rows by the composition's start time. */
export type Order = 'newest' | 'oldest' | 'none';

/** What the form holds. */
export type Spec = {
    shape: Shape;
    points: string[];
    conditions: Condition[];
    all: boolean;
    /** Groups beside the conditions, matched as one condition each. */
    groups: Group[];
    order: Order;
    limit: string;
};

/** The AQL the builder wrote and the values of its parameters by name. */
export type Composed = { aql: string; parameters: Record<string, string> };

/** The letter an alias of each RM type starts with. */
const LETTERS: Record<string, string> = {
    OBSERVATION: 'o',
    EVALUATION: 'v',
    INSTRUCTION: 'i',
    ACTION: 'a',
    ADMIN_ENTRY: 'd',
    SECTION: 's',
    CLUSTER: 'k',
    ELEMENT: 'l',
};

/** An AQL identifier from `text`: letters, digits and underscores, starting with a letter. */
function identifier(text: string): string {
    const word = text.replaceAll(/[^A-Za-z0-9_]/g, '_').replace(/^[^A-Za-z]+/, '');
    return word === '' ? 'value' : word;
}

/** The path a point is selected and compared by, from its root's alias. */
function compared(point: BuildPoint, alias: string): string {
    return `${alias}/${point.path}/${point.compared}`;
}

/**
 * The AQL the form `spec` writes over the template `built`, every value it compares a parameter:
 * `$template` holds the template id and `$v1`, `$v2` and on the condition values, in their order.
 */
export function compose(built: Built, spec: Spec): Composed {
    const byKey = new Map(built.points.map((point) => [point.key, point]));
    const selected = spec.shape === 'points' ? spec.points.flatMap((key) => byKey.get(key) ?? []) : [];
    const filled = (conditions: Condition[]) =>
        conditions.flatMap((condition) => {
            const point = byKey.get(condition.key);
            return point && condition.value.trim() !== '' ? [{ condition, point }] : [];
        });
    const aliases = new Map<string, string>();
    const roots: { alias: string; rmType: string; archetypeId: string }[] = [];
    const aliasOf = (point: BuildPoint): string => {
        if (point.root.archetypeId === built.composition) return 'c';
        const known = aliases.get(point.root.archetypeId);
        if (known) return known;
        const letter = LETTERS[point.root.rmType] ?? 'x';
        const taken = roots.filter((root) => root.alias.startsWith(letter)).length;
        const alias = taken === 0 ? letter : `${letter}${String(taken + 1)}`;
        aliases.set(point.root.archetypeId, alias);
        roots.push({ alias, rmType: point.root.rmType, archetypeId: point.root.archetypeId });
        return alias;
    };
    const names = new Set(['time', 'uid']);
    const columns = selected.flatMap((point) => {
        let name = identifier(point.id);
        for (let index = 2; names.has(name); index++) name = `${identifier(point.id)}_${String(index)}`;
        for (const used of [name, name + BOUND, name + UNIT]) names.add(used);
        const alias = aliasOf(point);
        const columns = [`${compared(point, alias)} AS ${name}`];
        // NOTE: RM 1.2.0 DV_QUANTIFIED.magnitude_status: "< 5" is no 5, so the bound and, where the
        // template allows several, the unit stand beside the magnitude.
        if (point.compared === 'magnitude') {
            columns.push(`${alias}/${point.path}/magnitude_status AS ${name}${BOUND}`);
            if (point.units.length > 1) columns.push(`${alias}/${point.path}/units AS ${name}${UNIT}`);
        }
        return columns;
    });
    const parameters: Record<string, string> = { template: built.id };
    let written = 0;
    const clause = ({ condition, point }: { condition: Condition; point: BuildPoint }) => {
        written += 1;
        const name = `v${String(written)}`;
        parameters[name] = condition.value.trim();
        const alias = aliasOf(point);
        const compare = `${compared(point, alias)} ${condition.op} $${name}`;
        if (point.rmType !== 'DV_QUANTITY' || point.units.length < 2 || condition.unit === '') return compare;
        parameters[`${name}_unit`] = condition.unit;
        return `(${compare} AND ${alias}/${point.path}/units = $${name}_unit)`;
    };
    const joined = (parts: string[], all: boolean) =>
        parts.length > 1 ? `(${parts.join(all ? ' AND ' : ' OR ')})` : (parts[0] ?? '');
    const clauses = [
        ...filled(spec.conditions).map(clause),
        ...spec.groups.map((group) => joined(filled(group.conditions).map(clause), group.all)),
    ].filter((part) => part !== '');
    let select: string;
    if (spec.shape === 'count') select = 'COUNT(c/uid/value) AS n';
    else if (spec.shape === 'ehrs') select = 'DISTINCT e/ehr_id/value AS ehr_id';
    else if (spec.shape === 'compositions')
        select = 'c/context/start_time/value AS time, c/name/value AS name, c/uid/value AS uid';
    else select = ['c/context/start_time/value AS time', ...columns, 'c/uid/value AS uid'].join(',\n  ');
    let from = `FROM EHR e CONTAINS COMPOSITION c[${built.composition}]`;
    const contained = roots.map((root) => `${root.rmType} ${root.alias}[${root.archetypeId}]`);
    if (contained.length === 1) from += `\n  CONTAINS ${contained[0] ?? ''}`;
    else if (contained.length > 1) from += `\n  CONTAINS (${contained.join(' AND ')})`;
    const where = ['c/archetype_details/template_id/value = $template'];
    if (clauses.length > 0) where.push(joined(clauses, spec.all));
    const lines = [`SELECT\n  ${select}`, from, `WHERE ${where.join('\n  AND ')}`];
    const ordered = spec.shape === 'points' || spec.shape === 'compositions';
    if (ordered && spec.order !== 'none')
        lines.push(`ORDER BY c/context/start_time/value ${spec.order === 'newest' ? 'DESC' : 'ASC'}`);
    const limit = Number.parseInt(spec.limit, 10);
    if (spec.shape !== 'count' && Number.isInteger(limit) && limit > 0) lines.push(`LIMIT ${String(limit)}`);
    return { aql: lines.join('\n'), parameters };
}

/** A query on its way between the builder and the AQL page: the form it came from and what that wrote. */
export type Handed = Composed & { template: string; spec: Spec };

let handed: { to: 'aql' | 'build'; query: Handed } | null = null;

/**
 * Keeps `query` for the page `to`, which opens next. It stays in this tab's memory: a compared value
 * can be health data, so it reaches no address and no storage.
 */
export function handOver(to: 'aql' | 'build', query: Handed) {
    handed = { to, query };
}

/** The query kept for the page `to`, or null. */
export function handedOver(to: 'aql' | 'build'): Handed | null {
    return handed?.to === to ? handed.query : null;
}

/** Forgets the query on its way, once its page has taken it. */
export function taken() {
    handed = null;
}
