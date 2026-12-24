// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The reading of a composition's canonical JSON (openEHR ITS-JSON, RM 1.2.0): its context and each
// entry with the elements it records, by template path. The server checked the document against the
// RM types before it sent it; this file only reads it.

import { plainMagnitude, type WriteMagnitude } from '@/lib/magnitude';

/** A node of a canonical JSON document. */
type Node = { readonly [key: string]: unknown };

/** One recorded value: the names that lead to it and the value as text. */
export type Line = { label: string; value: string };

/** One entry of the content: its name, its archetype and its lines. */
export type Entry = { title: string; archetype: string | null; lines: Line[] };

/** The facts of the composition itself. */
export type Facts = {
    template: string | null;
    archetype: string | null;
    category: string | null;
    start: string | null;
    setting: string | null;
    facility: string | null;
    composer: string | null;
    language: string | null;
};

/** A composition as the page reads it. */
export type Reading = { facts: Facts; entries: Entry[]; archetypes: string[] };

/** `value` as a node, or none. */
function node(value: unknown): Node | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Node) : null;
}

/** The text at `path` below `value`, or none. */
function at(value: unknown, ...path: string[]): string | null {
    let here: unknown = value;
    for (const key of path) here = node(here)?.[key];
    return typeof here === 'string' || typeof here === 'number' ? String(here) : null;
}

/** The name of a locatable. */
function nameOf(value: unknown): string | null {
    return at(value, 'name', 'value');
}

/** The archetype id of an archetype root, else its node id. */
function archetypeOf(value: unknown): string | null {
    return at(value, 'archetype_details', 'archetype_id', 'value') ?? at(value, 'archetype_node_id');
}

/** The print symbol of each UCUM unit the CDR's terminology server answered one for, by code. */
export type UnitSymbols = Readonly<Record<string, string>>;

/** UCUM's code system URI, the system of a `DV_QUANTITY`'s units when it names none. */
const UCUM = 'http://unitsofmeasure.org';

/** The unit of a quantity as it is displayed: its own display name, its print symbol, else its code. */
function unitText(quantity: Node, symbols: UnitSymbols): string | null {
    const code = at(quantity, 'units');
    const symbol = (at(quantity, 'units_system') ?? UCUM) === UCUM ? symbols[code ?? ''] : undefined;
    return at(quantity, 'units_display_name') ?? symbol ?? code;
}

/** `text` behind the bound the value carries (`DV_QUANTIFIED.magnitude_status`): "< 5". */
function bounded(data: Node, text: string): string {
    const status = at(data, 'magnitude_status');
    return status === null || status === '=' ? text : `${status} ${text}`;
}

/** The number at `key` of `data`, written with the decimals its `precision` states. */
function magnitude(data: Node, key: string, write: WriteMagnitude): string {
    const value = data[key];
    const precision = data.precision;
    return typeof value === 'number' ? write(value, typeof precision === 'number' ? precision : null) : '';
}

/** A `DV_INTERVAL` as text, an open side by its comparison. */
function intervalText(data: Node, symbols: UnitSymbols, write: WriteMagnitude): string {
    const lower = valueText(data.lower, symbols, write);
    const upper = valueText(data.upper, symbols, write);
    if (lower === '') return upper === '' ? '' : `${data.upper_included === false ? '<' : '≤'} ${upper}`;
    if (upper === '') return `${data.lower_included === false ? '>' : '≥'} ${lower}`;
    return `${lower} – ${upper}`;
}

/** A data value as text, by its RM type (RM 1.2.0 data types), its unit by `symbols`, a magnitude by `write`. */
export function valueText(value: unknown, symbols: UnitSymbols, write: WriteMagnitude = plainMagnitude): string {
    const data = node(value);
    if (!data) return '';
    switch (data._type) {
        case 'DV_QUANTITY':
            return bounded(
                data,
                [magnitude(data, 'magnitude', write), unitText(data, symbols)].filter(Boolean).join(' '),
            );
        case 'DV_COUNT':
            return bounded(data, magnitude(data, 'magnitude', write));
        case 'DV_PROPORTION':
            // NOTE: RM 1.2.0 PROPORTION_KIND: 2 is pk_percent, whose denominator is always 100.
            return bounded(
                data,
                data.type === 2
                    ? `${magnitude(data, 'numerator', write)} %`
                    : `${magnitude(data, 'numerator', write)}/${magnitude(data, 'denominator', write)}`,
            );
        case 'DV_ORDINAL':
        case 'DV_SCALE':
            return [at(data, 'value'), at(data, 'symbol', 'value')].filter(Boolean).join(' ');
        case 'DV_BOOLEAN':
            return at(data, 'value') ?? '';
        case 'DV_IDENTIFIER':
            return at(data, 'id') ?? '';
        case 'DV_MULTIMEDIA':
            return at(data, 'alternate_text') ?? at(data, 'media_type', 'code_string') ?? 'DV_MULTIMEDIA';
        case 'DV_INTERVAL':
            return intervalText(data, symbols, write);
        default:
            return bounded(data, at(data, 'value') ?? at(data, '_type') ?? '');
    }
}

/** Every element below `value`, each labelled with the cluster names that lead to it. */
function lines(value: unknown, trail: string[], text: (value: unknown) => string, out: Line[]): void {
    if (Array.isArray(value)) {
        for (const item of value) lines(item, trail, text, out);
        return;
    }
    const here = node(value);
    if (!here) return;
    if (here._type === 'ELEMENT') {
        const label = [...trail, nameOf(here) ?? ''].filter(Boolean).join(' › ');
        const shown = here.value !== undefined ? text(here.value) : (at(here, 'null_flavour', 'value') ?? '');
        out.push({ label, value: shown });
        return;
    }
    const next = here._type === 'CLUSTER' ? [...trail, nameOf(here) ?? ''] : trail;
    for (const [key, child] of Object.entries(here)) {
        if (key === 'name' || key === 'archetype_details' || key === 'feeder_audit' || key === 'subject') continue;
        lines(child, next, text, out);
    }
}

/** The entries of a content list, a section's own entries among them. */
function entries(content: unknown, text: (value: unknown) => string, out: Entry[]): void {
    if (!Array.isArray(content)) return;
    for (const item of content) {
        const here = node(item);
        if (!here) continue;
        if (here._type === 'SECTION') {
            entries(here.items, text, out);
            continue;
        }
        const found: Line[] = [];
        lines(here, [], text, found);
        out.push({ title: nameOf(here) ?? '', archetype: archetypeOf(here), lines: found });
    }
}

/** The reading of the canonical JSON `document`, each unit by `symbols` and each magnitude by `write`. */
export function readComposition(document: string, symbols: UnitSymbols, write?: WriteMagnitude): Reading {
    const composition = node(JSON.parse(document)) ?? {};
    const content: Entry[] = [];
    entries(composition.content, (value) => valueText(value, symbols, write), content);
    const context = node(composition.context);
    return {
        facts: {
            template: at(composition, 'archetype_details', 'template_id', 'value'),
            archetype: archetypeOf(composition),
            category: at(composition, 'category', 'value'),
            start: at(context, 'start_time', 'value'),
            setting: at(context, 'setting', 'value'),
            facility: at(context, 'health_care_facility', 'name'),
            composer: at(composition, 'composer', 'name'),
            language: at(composition, 'language', 'code_string'),
        },
        entries: content,
        archetypes: [...new Set(content.map((entry) => entry.archetype).filter((id): id is string => id !== null))],
    };
}

/** The lines of the canonical JSON `document` of an `ITEM_STRUCTURE`, each unit by its code. */
export function readStructure(document: string): Line[] {
    const found: Line[] = [];
    lines(JSON.parse(document), [], (value) => valueText(value, {}), found);
    return found;
}

/** One row of a comparison: a label with its value before and after, either absent. */
export type Change = { label: string; before: string | null; after: string | null };

/**
 * The lines of `before` and `after` side by side, in the order they first appear. A label that
 * repeats, such as the value of each event of one observation, is numbered, so none hides another.
 */
export function compare(before: Reading | null, after: Reading): Change[] {
    const flat = (reading: Reading | null) => {
        const values = new Map<string, string>();
        const seen = new Map<string, number>();
        for (const entry of reading?.entries ?? []) {
            for (const line of entry.lines) {
                const label = `${entry.title} › ${line.label}`;
                const nth = (seen.get(label) ?? 0) + 1;
                seen.set(label, nth);
                values.set(nth === 1 ? label : `${label} (${String(nth)})`, line.value);
            }
        }
        return values;
    };
    const left = flat(before);
    const right = flat(after);
    const labels = [...new Set([...left.keys(), ...right.keys()])];
    return labels.map((label) => ({ label, before: left.get(label) ?? null, after: right.get(label) ?? null }));
}
