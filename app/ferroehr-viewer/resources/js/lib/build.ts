// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { BuildPoint, BuildRoot, Built } from '@/types/view';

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

/** The column of the document's start time (`EVENT_CONTEXT.start_time`). */
export const TIME = 'time';

/** What a magnitude's column name takes for the column of its bound (`DV_QUANTIFIED.magnitude_status`). */
export const BOUND = '_bound';

/** What a quantity's column name takes for the column of its unit. */
export const UNIT = '_unit';

/** What a point's column name takes for what an interval's value is, such as a mean (`INTERVAL_EVENT.math_function`). */
export const FUNCTION = '_function';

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
    /** Whether an entry about someone else counts too, such as a foetus or a donor (`ENTRY.subject`). */
    everyone: boolean;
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
};

/** An AQL identifier from `text`: letters, digits and underscores, starting with a letter. */
function identifier(text: string): string {
    const word = text.replaceAll(/[^A-Za-z0-9_]/g, '_').replace(/^[^A-Za-z]+/, '');
    return word === '' ? 'value' : word;
}

/** Whether a value of `point` says nothing without its unit: a quantity the template gives no one unit. */
export function needsUnit(point: BuildPoint): boolean {
    return point.rmType === 'DV_QUANTITY' && point.units.length !== 1;
}

/** Whether `point` holds yes or no. */
export function isYesNo(point: BuildPoint | undefined): boolean {
    return point?.rmType === 'DV_BOOLEAN';
}

/** The comparisons a condition on `point` makes: codes, and yes and no, have no order. */
export function operatorsOf(point: BuildPoint | undefined): readonly Operator[] {
    return point && (point.choices.length > 0 || isYesNo(point)) ? ['=', '!='] : OPERATORS;
}

/** A condition on `point` before it is filled in. */
export function blankOn(point: BuildPoint): Condition {
    return { key: point.key, op: operatorsOf(point).includes('>=') ? '>=' : '=', value: '', unit: '' };
}

/** `value` as a parameter of a text: one that reads as a number is quoted, since the CDR would get a number. */
function asText(value: string): string {
    return value !== '' && Number.isFinite(Number(value)) ? `"${value}"` : value;
}

/** Whether a condition on `point` compares numbers. */
function isNumeric(point: BuildPoint): boolean {
    return point.compared === 'magnitude' || point.rmType === 'DV_ORDINAL';
}

/** The RM types whose value can be a bound, such as "< 5" (RM 1.2.0 `DV_QUANTIFIED.magnitude_status`). */
const BOUNDED = new Set(['DV_QUANTITY', 'DV_COUNT', 'DV_DATE', 'DV_DATE_TIME']);

/** Whether a value of `point` can be a bound. */
export function canBeBound(point: BuildPoint): boolean {
    return BOUNDED.has(point.rmType);
}

/**
 * The test of the value at `value` by `op` against `limit`, with each bound for which it may hold: "> 300"
 * may be at least 350, and may be at most 350.
 *
 * NOTE: RM 1.2.0 DV_QUANTIFIED compares magnitudes alone (`less_than`), and QUERY 1.1 names no bound, so
 * this is our own design: a bound that may meet a condition is found, since a silent no can hide a patient.
 * "~" states no range, so its number decides.
 */
function mayHold(value: string, compared: string, op: Operator, limit: string): string {
    const status = `${value}/magnitude_status`;
    const plain = `${value}/${compared} ${op} ${limit}`;
    const above = `${status} matches {'>', '>='}`;
    const below = `${status} matches {'<', '<='}`;
    if (op === '>' || op === '>=') return `(${plain} OR ${above})`;
    if (op === '<' || op === '<=') return `(${plain} OR ${below})`;
    if (op === '!=') return `(${plain} OR ${status} matches {'<', '<=', '>', '>='})`;
    return (
        `(${plain} OR (${above} AND ${value}/${compared} < ${limit})` +
        ` OR (${below} AND ${value}/${compared} > ${limit}))`
    );
}

/** What a condition on `point` still lacks before it can be asked, or null. */
export function lacks(condition: Condition, point: BuildPoint | undefined): 'value' | 'number' | 'unit' | null {
    if (!point || condition.value.trim() === '') return 'value';
    if (isYesNo(point) && !['true', 'false'].includes(condition.value)) return 'value';
    if (isNumeric(point) && !/^-?\d+(\.\d+)?$/.test(condition.value.trim())) return 'number';
    return needsUnit(point) && condition.unit.trim() === '' ? 'unit' : null;
}

/** Whether a condition of `spec` lacks something, so that its query would ask for more than the form says. */
export function unfinished(built: Built, spec: Spec): boolean {
    return [...spec.conditions, ...spec.groups.flatMap((group) => group.conditions)].some(
        (condition) =>
            lacks(
                condition,
                built.points.find((point) => point.key === condition.key),
            ) !== null,
    );
}

/**
 * The entry at `at` is about the patient: its subject is a `PARTY_SELF` (RM 1.2.0
 * `ENTRY.subject_is_self`), or its relationship is openEHR's own code 0, "self".
 */
function ofThePatient(at: string): string {
    const relationship = `${at}/subject/relationship/defining_code`;
    return (
        `(${at}/subject_is_self = true OR (${relationship}/terminology_id/value = 'openehr'` +
        ` AND ${relationship}/code_string = '0'))`
    );
}

/**
 * The path to `root` whose last step keeps to the entries {@link ofThePatient} takes. A node predicate has no
 * brackets of its own (AQL 1.1.0 `nodePredicate`), so each side of its `or` names the entry.
 */
function stepOfThePatient(root: BuildRoot): string {
    const relationship = 'subject/relationship/defining_code';
    return (
        `${root.path.slice(0, -1)} and subject_is_self = true` +
        ` or ${root.predicate} and ${relationship}/terminology_id/value = 'openehr'` +
        ` and ${relationship}/code_string = '0']`
    );
}

/** A condition with its data point. */
type Asked = { condition: Condition; point: BuildPoint };

/** The entries every document that matches `parts` holds: with `all` those of any part, else those of each. */
function required(parts: Set<string>[], all: boolean): Set<string> {
    const [first, ...rest] = parts;
    if (!first) return new Set();
    if (all) return new Set(parts.flatMap((part) => [...part]));
    return new Set([...first].filter((key) => rest.every((part) => part.has(key))));
}

/**
 * The AQL the form `spec` writes over the template `built`, every value it compares a parameter:
 * `$template` holds the template id and `$v1`, `$v2` and on the condition values, in their order.
 *
 * An entry every match holds is a variable of the `FROM` clause. One a match can do without is read
 * by its path from the composition, since `CONTAINS` would leave out each document without it.
 */
export function compose(built: Built, spec: Spec): Composed {
    const byKey = new Map(built.points.map((point) => [point.key, point]));
    const selected = spec.shape === 'points' ? spec.points.flatMap((key) => byKey.get(key) ?? []) : [];
    const filled = (conditions: Condition[]): Asked[] =>
        conditions.flatMap((condition) => {
            const point = byKey.get(condition.key);
            return point && lacks(condition, point) === null ? [{ condition, point }] : [];
        });
    const direct = filled(spec.conditions);
    const groups = spec.groups
        .map((group) => ({ all: group.all, asked: filled(group.conditions) }))
        .filter(({ asked }) => asked.length > 0);
    const asked = [...direct, ...groups.flatMap((group) => group.asked)];
    const roots = new Map(
        [...selected, ...asked.map(({ point }) => point)]
            .filter((point) => point.root.key !== '')
            .map((point) => [point.root.key, point.root]),
    );
    const rootOf = ({ point }: Asked) => new Set([point.root.key]);
    const inEvery = required(
        [...direct.map(rootOf), ...groups.map((group) => required(group.asked.map(rootOf), group.all))],
        spec.all,
    );
    const only = roots.size === 1 && asked.every(({ point }) => !roots.has(point.root.key));

    const aliases = new Map<string, string>([['', 'c']]);
    const contained: string[] = [];
    const letters = new Map<string, number>();
    for (const [key, root] of roots) {
        if (!only && !inEvery.has(key)) {
            // NOTE: RM 1.2.0 ENTRY.subject in the step's own predicate: an entry about someone else then empties
            // its cells, where a test in WHERE would take the whole row away.
            const own = spec.shape === 'points' && !spec.everyone;
            aliases.set(key, `c/${own ? stepOfThePatient(root) : root.path}`);
            continue;
        }
        const letter = LETTERS[root.rmType] ?? 'x';
        const taken = (letters.get(letter) ?? 0) + 1;
        letters.set(letter, taken);
        const alias = taken === 1 ? letter : `${letter}${String(taken)}`;
        aliases.set(key, alias);
        contained.push([...root.within, `${root.rmType} ${alias}[${root.predicate}]`].join(' CONTAINS '));
    }
    const at = (key: string) => aliases.get(key) ?? 'c';
    const from = (point: BuildPoint) => at(point.root.key);
    const isContained = (key: string) => !at(key).startsWith('c');

    const names = new Set([TIME, 'uid']);
    const named = (id: string, ...more: string[]) => {
        let name = identifier(id);
        for (let index = 2; names.has(name); index++) name = `${identifier(id)}_${String(index)}`;
        for (const used of ['', ...more]) names.add(name + used);
        return name;
    };
    const columns = selected.flatMap((point) => {
        const name = named(point.id, BOUND, UNIT, FUNCTION);
        const value = `${from(point)}/${point.path}`;
        const written = [`${value}/${point.compared} AS ${name}`];
        // NOTE: RM 1.2.0 DV_QUANTIFIED.magnitude_status, DV_QUANTITY.units and INTERVAL_EVENT.math_function:
        // "< 5" is no 5, a magnitude is one of its unit, and a mean over a day is no reading.
        if (canBeBound(point)) written.push(`${value}/magnitude_status AS ${name}${BOUND}`);
        if (point.rmType === 'DV_QUANTITY') written.push(`${value}/units AS ${name}${UNIT}`);
        if (point.event) written.push(`${from(point)}/${point.event}/math_function/value AS ${name}${FUNCTION}`);
        return written;
    });
    const read = new Set(selected.map((point) => point.root.key).filter((key) => key !== ''));
    if (spec.everyone) {
        for (const key of read) {
            columns.push(`${at(key)}/subject_is_self AS ${named('about_patient')}`);
            columns.push(`${at(key)}/subject/relationship/value AS ${named('relationship')}`);
        }
    }

    const parameters: Record<string, string> = { template: built.id };
    let count = 0;
    const clause = ({ condition, point }: Asked) => {
        const value = `${from(point)}/${point.path}`;
        const elsewhere = point.root.key !== '' && !isContained(point.root.key);
        const whose = elsewhere && spec.shape !== 'points' && !spec.everyone ? [ofThePatient(from(point))] : [];
        // NOTE: AQL 1.1.0 `primitive`: a boolean is written `true` or `false`; a parameter's field would send text.
        if (isYesNo(point)) {
            const tests = [`${value}/${point.compared} ${condition.op} ${condition.value}`, ...whose];
            return tests.length > 1 ? `(${tests.join(' AND ')})` : (tests[0] ?? '');
        }
        count += 1;
        const name = `v${String(count)}`;
        const asked = condition.value.trim();
        parameters[name] = isNumeric(point) ? asked : asText(asked);
        // NOTE: RM 1.2.0 DV_CODED_TEXT.defining_code: the text of a code is in the language of the record, so a
        // point whose codes are known is compared by its code.
        const compared = point.choices.length > 0 ? 'defining_code/code_string' : point.compared;
        const tests = [
            canBeBound(point)
                ? mayHold(value, compared, condition.op, `$${name}`)
                : `${value}/${compared} ${condition.op} $${name}`,
        ];
        if (needsUnit(point)) {
            parameters[`${name}_unit`] = condition.unit.trim();
            tests.push(`${value}/units = $${name}_unit`);
        }
        tests.push(...whose);
        return tests.length > 1 ? `(${tests.join(' AND ')})` : (tests[0] ?? '');
    };
    const joined = (parts: string[], all: boolean) =>
        parts.length > 1 ? `(${parts.join(all ? ' AND ' : ' OR ')})` : (parts[0] ?? '');
    const clauses = [...direct.map(clause), ...groups.map((group) => joined(group.asked.map(clause), group.all))];

    let select: string;
    if (spec.shape === 'count') select = 'COUNT(DISTINCT c/uid/value) AS n';
    else if (spec.shape === 'ehrs') select = 'DISTINCT e/ehr_id/value AS ehr_id';
    else if (spec.shape === 'compositions')
        select = `c/context/start_time/value AS ${TIME}, c/name/value AS name, c/uid/value AS uid`;
    else select = [`c/context/start_time/value AS ${TIME}`, ...columns, 'c/uid/value AS uid'].join(',\n  ');
    let source = `FROM EHR e CONTAINS COMPOSITION c[${built.composition}]`;
    if (contained.length === 1) source += `\n  CONTAINS ${contained[0] ?? ''}`;
    else if (contained.length > 1)
        source += `\n  CONTAINS (${contained.map((one) => (one.includes(' CONTAINS ') ? `(${one})` : one)).join(' AND ')})`;
    const where = ['c/archetype_details/template_id/value = $template'];
    if (!spec.everyone) where.push(...[...roots.keys()].filter(isContained).map((key) => ofThePatient(at(key))));
    if (clauses.length > 0) where.push(joined(clauses, spec.all));
    // A document with none of the chosen entries has no value to list.
    const listed = selected.length > 0 && read.size > 0 && selected.every((point) => point.root.key !== '');
    if (listed && ![...read].some(isContained))
        where.push(
            joined(
                [...read].map((key) => `EXISTS ${at(key)}`),
                false,
            ),
        );
    const lines = [`SELECT\n  ${select}`, source, `WHERE ${where.join('\n  AND ')}`];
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
