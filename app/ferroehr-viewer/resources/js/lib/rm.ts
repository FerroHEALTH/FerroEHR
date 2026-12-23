// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The reading of a composition's canonical JSON (openEHR ITS-JSON, RM 1.2.0): its context and each
// entry with the elements it records, by template path. The server checked the document against the
// RM types before it sent it; this file only reads it.

import { fill } from '@/lib/format';
import { plainMagnitude, type WriteMagnitude } from '@/lib/magnitude';

/** A node of a canonical JSON document. */
type Node = { readonly [key: string]: unknown };

/** One recorded value: the names that lead to it, the value as text and what the record says of it. */
export type Line = { label: string; value: string; notes: string[] };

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

/** How a text of a data value is written: its magnitudes, and the words for yes and no. */
export type ValueWriting = Readonly<{ magnitude: WriteMagnitude; yes: string; no: string }>;

/** The writing of a file: a decimal point, no grouping, and the JSON names of a boolean. */
const PLAIN: ValueWriting = { magnitude: plainMagnitude, yes: 'true', no: 'false' };

/**
 * A `DV_INTERVAL` as text (BASE 1.3.0 `INTERVAL`): "3.5 – 5" with both limits included, and each limit
 * by its comparison where one is excluded or open.
 */
function intervalText(data: Node, symbols: UnitSymbols, by: ValueWriting): string {
    const lower = data.lower_unbounded === true ? '' : valueText(data.lower, symbols, by);
    const upper = data.upper_unbounded === true ? '' : valueText(data.upper, symbols, by);
    if (lower && upper && data.lower_included !== false && data.upper_included !== false) return `${lower} – ${upper}`;
    return [
        lower && `${data.lower_included === false ? '>' : '≥'} ${lower}`,
        upper && `${data.upper_included === false ? '<' : '≤'} ${upper}`,
    ]
        .filter(Boolean)
        .join(', ');
}

/** A `DV_PROPORTION` as its kind presents it (RM 1.2.0 `PROPORTION_KIND`). */
function proportionText(data: Node, write: WriteMagnitude): string {
    const numerator = magnitude(data, 'numerator', write);
    const denominator = magnitude(data, 'denominator', write);
    const [n, d] = [data.numerator, data.denominator];
    if (data.type === 1) return numerator;
    if (data.type === 2) return `${numerator} %`;
    if (data.type === 4 && typeof n === 'number' && typeof d === 'number' && d > 0 && Math.abs(n) > d) {
        const whole = Math.trunc(n / d);
        const rest = Math.abs(n % d);
        return rest === 0 ? write(whole, 0) : `${write(whole, 0)} ${write(rest, 0)}/${denominator}`;
    }
    return `${numerator}/${denominator}`;
}

/**
 * `text` with the accuracy the value carries: a half range in its own unit or in percent
 * (`DV_AMOUNT.accuracy`, where -1 says that none was recorded), or a duration for a date or a time.
 */
function accurate(data: Node, text: string, write: WriteMagnitude): string {
    const accuracy = data.accuracy;
    if (typeof accuracy === 'number')
        return accuracy < 0
            ? text
            : `${text} ± ${write(accuracy, null)}${data.accuracy_is_percent === true ? ' %' : ''}`;
    const span = at(accuracy, 'value');
    return span === null ? text : `${text} ± ${span}`;
}

/**
 * A data value as text, by its RM type (RM 1.2.0 `data_types`): the value itself with its bound, its
 * unit by `symbols` and its accuracy. What the record says about the value is in `valueNotes`.
 */
export function valueText(value: unknown, symbols: UnitSymbols, by: ValueWriting = PLAIN): string {
    const data = node(value);
    if (!data) return '';
    const write = by.magnitude;
    const quantified = (text: string) => accurate(data, bounded(data, text), write);
    switch (data._type) {
        case 'DV_BOOLEAN':
            return data.value === true ? by.yes : by.no;
        case 'DV_QUANTITY':
            return quantified([magnitude(data, 'magnitude', write), unitText(data, symbols)].filter(Boolean).join(' '));
        case 'DV_COUNT':
            return quantified(magnitude(data, 'magnitude', write));
        case 'DV_PROPORTION':
            return quantified(proportionText(data, write));
        case 'DV_DATE':
        case 'DV_TIME':
        case 'DV_DATE_TIME':
        case 'DV_DURATION':
            // A partial date or time ("2026-05") is what was recorded, so the text stays as stored.
            return quantified(at(data, 'value') ?? '');
        case 'DV_ORDINAL':
        case 'DV_SCALE':
            return [at(data, 'value'), at(data, 'symbol', 'value')].filter(Boolean).join(' ');
        case 'DV_IDENTIFIER':
            return at(data, 'id') ?? '';
        case 'DV_MULTIMEDIA':
            return (
                at(data, 'alternate_text') ?? at(data, 'uri', 'value') ?? at(data, 'media_type', 'code_string') ?? ''
            );
        case 'DV_INTERVAL':
            return intervalText(data, symbols, by);
        case 'DV_STATE':
        case 'DV_GENERAL_TIME_SPECIFICATION':
        case 'DV_PERIODIC_TIME_SPECIFICATION':
            return at(data, 'value', 'value') ?? '';
        case 'DV_PARAGRAPH':
            return Array.isArray(data.items) ? data.items.map((item) => at(item, 'value') ?? '').join('\n') : '';
        default:
            return at(data, 'value') ?? at(data, '_type') ?? '';
    }
}

/** The words of `valueNotes`, each with its place in braces. */
export type NoteWords = Readonly<{
    normal: Readonly<Record<string, string>>;
    normalRange: string;
    matches: Readonly<Record<string, string>>;
    language: string;
    link: string;
    type: string;
    issuer: string;
    assigner: string;
    bytes: string;
    formalism: string;
    terminal: string;
    absent: string;
}>;

/** The terminologies whose codes are the archetype's and openEHR's own names of the text beside them. */
const OWN = new Set(['local', 'openehr']);

/** A `CODE_PHRASE` as "SNOMED-CT 233604007", with the preferred term it carries. */
function codeText(value: unknown): string {
    const term = at(value, 'preferred_term');
    const code = [at(value, 'terminology_id', 'value'), at(value, 'code_string')].filter(Boolean).join(' ');
    return term === null ? code : `${code} (${term})`;
}

/** What a `DV_TEXT` or a `DV_CODED_TEXT` says beside its text. */
function textNotes(data: Node, words: NoteWords): string[] {
    const system = at(data, 'defining_code', 'terminology_id', 'value');
    const mappings = Array.isArray(data.mappings) ? data.mappings : [];
    const language = at(data, 'language', 'code_string');
    const link = at(data, 'hyperlink', 'value');
    return [
        system !== null && !OWN.has(system) ? codeText(data.defining_code) : '',
        ...mappings.map((mapping) =>
            fill(words.matches[at(mapping, 'match') ?? '?'] ?? '{code}', { code: codeText(node(mapping)?.target) }),
        ),
        language === null ? '' : fill(words.language, { code: language }),
        link === null ? '' : fill(words.link, { uri: link }),
    ];
}

/** What a `DV_ORDERED` says of its value against what is normal and other ranges. */
function rangeNotes(data: Node, symbols: UnitSymbols, words: NoteWords, by: ValueWriting): string[] {
    const status = at(data, 'normal_status', 'code_string');
    const range = (interval: unknown) => {
        const held = node(interval);
        return held ? intervalText(held, symbols, by) : '';
    };
    const normal = range(data.normal_range);
    const others = Array.isArray(data.other_reference_ranges) ? data.other_reference_ranges : [];
    return [
        status === null ? '' : (words.normal[status] ?? status),
        normal === '' ? '' : fill(words.normalRange, { range: normal }),
        ...others.map((one) => `${at(one, 'meaning', 'value') ?? ''}: ${range(node(one)?.range)}`),
    ];
}

/**
 * What the record says about a data value beside the value itself, each in words: where it lies to
 * what is normal, its codes and mappings, whose identifier it is, what a file holds.
 */
export function valueNotes(value: unknown, symbols: UnitSymbols, words: NoteWords, by: ValueWriting = PLAIN): string[] {
    const data = node(value);
    if (!data) return [];
    const said = (word: string, key: string) => {
        const text = at(data, key);
        return text === null ? '' : fill(word, { value: text });
    };
    const notes = () => {
        switch (data._type) {
            case 'DV_TEXT':
            case 'DV_CODED_TEXT':
                return textNotes(data, words);
            case 'DV_PARAGRAPH':
                return Array.isArray(data.items)
                    ? data.items.flatMap((item) => valueNotes(item, symbols, words, by))
                    : [];
            case 'DV_ORDINAL':
            case 'DV_SCALE':
                return [...textNotes(node(data.symbol) ?? {}, words), ...rangeNotes(data, symbols, words, by)];
            case 'DV_STATE':
                return [data.is_terminal === true ? words.terminal : ''];
            case 'DV_IDENTIFIER':
                return [said(words.type, 'type'), said(words.issuer, 'issuer'), said(words.assigner, 'assigner')];
            case 'DV_MULTIMEDIA':
                return [
                    at(data, 'media_type', 'code_string') ?? '',
                    typeof data.size === 'number' ? fill(words.bytes, { value: by.magnitude(data.size, 0) }) : '',
                    at(data, 'alternate_text') === null ? '' : (at(data, 'uri', 'value') ?? ''),
                ];
            case 'DV_PARSABLE':
                return [said(words.formalism, 'formalism')];
            default:
                return rangeNotes(data, symbols, words, by);
        }
    };
    const text = valueText(data, symbols, by);
    return notes().filter((note) => note !== '' && note !== text);
}

/** Why an element has no value: its null flavour, with the reason it gives. */
function absence(element: Node, words: NoteWords): string {
    const flavour = [at(element, 'null_flavour', 'value'), at(element, 'null_reason', 'value')].filter(Boolean);
    return fill(words.absent, { why: flavour.join(', ') });
}

/** How a composition's values are read: the symbols of its units, and the page's words and numbers. */
export type ReadingWords = Readonly<{ symbols: UnitSymbols; words: NoteWords; by: ValueWriting }>;

/** Every element below `value`, each labelled with the cluster names that lead to it. */
function lines(value: unknown, trail: string[], how: ReadingWords, out: Line[]): void {
    if (Array.isArray(value)) {
        for (const item of value) lines(item, trail, how, out);
        return;
    }
    const here = node(value);
    if (!here) return;
    if (here._type === 'ELEMENT') {
        const label = [...trail, nameOf(here) ?? ''].filter(Boolean).join(' › ');
        const isNull = node(here.value) === null;
        out.push({
            label,
            value: isNull ? absence(here, how.words) : valueText(here.value, how.symbols, how.by),
            notes: isNull ? [] : valueNotes(here.value, how.symbols, how.words, how.by),
        });
        return;
    }
    const next = here._type === 'CLUSTER' ? [...trail, nameOf(here) ?? ''] : trail;
    for (const [key, child] of Object.entries(here)) {
        if (key === 'name' || key === 'archetype_details' || key === 'feeder_audit' || key === 'subject') continue;
        lines(child, next, how, out);
    }
}

/** The entries of a content list, a section's own entries among them. */
function entries(content: unknown, how: ReadingWords, out: Entry[]): void {
    if (!Array.isArray(content)) return;
    for (const item of content) {
        const here = node(item);
        if (!here) continue;
        if (here._type === 'SECTION') {
            entries(here.items, how, out);
            continue;
        }
        const found: Line[] = [];
        lines(here, [], how, found);
        out.push({ title: nameOf(here) ?? '', archetype: archetypeOf(here), lines: found });
    }
}

/** The reading of the canonical JSON `document`, its values written as `how` says. */
export function readComposition(document: string, how: ReadingWords): Reading {
    const composition = node(JSON.parse(document)) ?? {};
    const content: Entry[] = [];
    entries(composition.content, how, content);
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
                values.set(nth === 1 ? label : `${label} (${String(nth)})`, [line.value, ...line.notes].join(' · '));
            }
        }
        return values;
    };
    const left = flat(before);
    const right = flat(after);
    const labels = [...new Set([...left.keys(), ...right.keys()])];
    return labels.map((label) => ({ label, before: left.get(label) ?? null, after: right.get(label) ?? null }));
}
