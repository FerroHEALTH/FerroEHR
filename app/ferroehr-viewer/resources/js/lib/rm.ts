// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The reading of a composition's canonical JSON (openEHR ITS-JSON, RM 1.2.0): its context and each
// entry with the elements it records, by template path. The server checked the document against the
// RM types before it sent it; this file only reads it.

import { fill } from '@/lib/format';
import { plainMagnitude, type WriteMagnitude } from '@/lib/magnitude';

/** A node of a canonical JSON document. */
type Node = { readonly [key: string]: unknown };

/**
 * One recorded value: the names that lead to it, the value as text and what the record says of it;
 * and the text it is stored as, where the value is a date or a time the page writes out.
 */
export type Line = {
    label: string;
    value: string;
    notes: string[];
    stored?: string;
    /** The address of an image the CDR keeps outside the document. */
    image?: string;
};

/**
 * One entry of the content: its name, its archetype, its lines, and what a reader must know before
 * them: that it is about another person than the patient, or an action that was not carried out.
 */
export type Entry = {
    title: string;
    archetype: string | null;
    lines: Line[];
    warnings?: string[];
    /** The names of the sections around it, outermost first. */
    within?: string[];
};

/**
 * A heading the author filed entries under (RM 1.2.0 `SECTION`): its name, what it says of its links and
 * its source, and what stands below it, as nested as it is stored.
 */
export type Section = { title: string; within: string[]; lines: Line[]; content: Content[] };

/** What stands at one place of a composition's content. */
export type Content = { entry: Entry; section?: undefined } | { section: Section; entry?: undefined };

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
export type Reading = {
    facts: Facts;
    context: Line[];
    /** The content as it is stored, its sections and their entries. */
    content: Content[];
    /** Every entry of the content, in its order. */
    entries: Entry[];
    archetypes: string[];
};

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

/** The unit of a quantity as it is displayed: its own display name, else its code. */
function unitText(quantity: Node): string | null {
    return at(quantity, 'units_display_name') ?? at(quantity, 'units');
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

/**
 * How a text of a data value is written: its magnitudes, the words for yes and no, and its dates and
 * times, which stand as they are stored where no writer is given.
 */
export type ValueWriting = Readonly<{
    magnitude: WriteMagnitude;
    yes: string;
    no: string;
    date?: (text: string) => string;
    time?: (text: string) => string;
}>;

/** The writing of a file: a decimal point, no grouping, and the JSON names of a boolean. */
const PLAIN: ValueWriting = { magnitude: plainMagnitude, yes: 'true', no: 'false' };

/**
 * A `DV_INTERVAL` as text (BASE 1.3.0 `INTERVAL`): "3.5 – 5" with both limits included, and each limit
 * by its comparison where one is excluded or open.
 */
function intervalText(data: Node, by: ValueWriting): string {
    const lower = data.lower_unbounded === true ? '' : valueText(data.lower, by);
    const upper = data.upper_unbounded === true ? '' : valueText(data.upper, by);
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

/** The address of a file, but for one in the CDR's object store, which says nothing to a reader. */
function linkOf(data: Node): string | null {
    const uri = at(data, 'uri', 'value');
    return uri?.startsWith('s3://') ? null : uri;
}

/**
 * A data value as text, by its RM type (RM 1.2.0 `data_types`): the value itself with its bound, its
 * unit and its accuracy. What the record says about the value is in `valueNotes`.
 */
export function valueText(value: unknown, by: ValueWriting = PLAIN): string {
    const data = node(value);
    if (!data) return '';
    const write = by.magnitude;
    const quantified = (text: string) => accurate(data, bounded(data, text), write);
    switch (data._type) {
        case 'DV_BOOLEAN':
            return data.value === true ? by.yes : by.no;
        case 'DV_QUANTITY':
            return quantified([magnitude(data, 'magnitude', write), unitText(data)].filter(Boolean).join(' '));
        case 'DV_COUNT':
            return quantified(magnitude(data, 'magnitude', write));
        case 'DV_PROPORTION':
            return quantified(proportionText(data, write));
        case 'DV_DATE':
        case 'DV_DATE_TIME':
        case 'DV_TIME': {
            const text = at(data, 'value') ?? '';
            const writer = data._type === 'DV_TIME' ? by.time : by.date;
            return quantified(text === '' ? '' : (writer?.(text) ?? text));
        }
        case 'DV_DURATION':
            return quantified(at(data, 'value') ?? '');
        case 'DV_ORDINAL':
        case 'DV_SCALE':
            return [at(data, 'value'), at(data, 'symbol', 'value')].filter(Boolean).join(' ');
        case 'DV_IDENTIFIER':
            return at(data, 'id') ?? '';
        case 'DV_MULTIMEDIA':
            return (
                at(data, 'alternate_text') ?? linkOf(data) ?? at(data, 'media_type', 'code_string') ?? ''
            );
        case 'DV_INTERVAL':
            return intervalText(data, by);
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
    entry: EntryWords;
}>;

/** The words of what an entry and its composition say around their values. */
export type EntryWords = Readonly<
    Record<
        | 'setting'
        | 'facility'
        | 'location'
        | 'composer'
        | 'start'
        | 'end'
        | 'entryLanguage'
        | 'territory'
        | 'participant'
        | 'subject'
        | 'about'
        | 'another'
        | 'patient'
        | 'provider'
        | 'guideline'
        | 'workflow'
        | 'origin'
        | 'period'
        | 'duration'
        | 'summary'
        | 'over'
        | 'samples'
        | 'state'
        | 'protocol'
        | 'time'
        | 'current'
        | 'step'
        | 'transition'
        | 'reason'
        | 'order'
        | 'narrative'
        | 'expiry'
        | 'asserted'
        | 'timing'
        | 'linked'
        | 'source'
        | 'feeder',
        string
    > & {
        /** The openEHR group `event math function`, by code. */
        functions: Readonly<Record<string, string>>;
        /** The openEHR group `instruction states`, by code. */
        states: Readonly<Record<string, string>>;
    }
>;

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
function rangeNotes(data: Node, words: NoteWords, by: ValueWriting): string[] {
    const status = at(data, 'normal_status', 'code_string');
    const range = (interval: unknown) => {
        const held = node(interval);
        return held ? intervalText(held, by) : '';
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
export function valueNotes(value: unknown, words: NoteWords, by: ValueWriting = PLAIN): string[] {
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
                return Array.isArray(data.items) ? data.items.flatMap((item) => valueNotes(item, words, by)) : [];
            case 'DV_ORDINAL':
            case 'DV_SCALE':
                return [...textNotes(node(data.symbol) ?? {}, words), ...rangeNotes(data, words, by)];
            case 'DV_STATE':
                return [data.is_terminal === true ? words.terminal : ''];
            case 'DV_IDENTIFIER':
                return [said(words.type, 'type'), said(words.issuer, 'issuer'), said(words.assigner, 'assigner')];
            case 'DV_MULTIMEDIA': {
                const size =
                    typeof data.size === 'number' ? fill(words.bytes, { value: by.magnitude(data.size, 0) }) : '';
                const kind = at(data, 'media_type', 'code_string') ?? '';
                return [
                    [kind === text ? '' : kind, size].filter((part) => part !== '').join(', '),
                    linkOf(data) ?? '',
                ];
            }
            case 'DV_PARSABLE':
                return [said(words.formalism, 'formalism')];
            default:
                return rangeNotes(data, words, by);
        }
    };
    const text = valueText(data, by);
    return notes().filter((note) => note !== '' && note !== text);
}

/** Why an element has no value: its null flavour, with the reason it gives. */
function absence(element: Node, words: NoteWords): string {
    const flavour = [at(element, 'null_flavour', 'value'), at(element, 'null_reason', 'value')].filter(Boolean);
    return fill(words.absent, { why: flavour.join(', ') });
}

/** The types whose text the page writes out, alone or as the limits of an interval. */
const DATED = new Set(['DV_DATE', 'DV_DATE_TIME', 'DV_TIME', 'DV_INTERVAL']);

/** The text a dated value is stored as, where the page writes it otherwise. */
function storedAs(value: unknown, how: ReadingWords): { stored?: string } {
    const type = node(value)?._type;
    if (typeof type !== 'string' || !DATED.has(type)) return {};
    const stored = valueText(value, { ...how.by, date: undefined, time: undefined });
    return stored === valueText(value, how.by) ? {} : { stored };
}

/** The kinds of image a browser draws, by their IANA media types. */
const DRAWN = new Set(['image/gif', 'image/jpeg', 'image/png', 'image/webp']);

/**
 * The image of a `DV_MULTIMEDIA` the CDR moved to its object store: an `s3` address without `data`. A
 * compressed one is left out, since a browser does not unpack it.
 */
function imageOf(value: unknown): { image?: string } {
    const data = node(value);
    const uri = at(value, 'uri', 'value');
    if (data?._type !== 'DV_MULTIMEDIA' || uri === null || !uri.startsWith('s3://')) return {};
    if (typeof data.data === 'string' || node(data.compression_algorithm) !== null) return {};
    const kind = at(value, 'media_type', 'code_string')?.toLowerCase() ?? '';
    return DRAWN.has(kind) ? { image: uri } : {};
}

/** How a composition's values are read: the page's words and numbers. */
export type ReadingWords = Readonly<{
    words: NoteWords;
    by: ValueWriting;
    /** Writes a recorded date and time, one it cannot read among them. */
    when: (moment: string) => string;
    /** Writes an ISO 8601 duration. */
    lasts: (duration: string) => string;
}>;

/** `0|self|` of the openEHR group `subject relationship`: the patient. */
const SELF = '0';

/** `640|actual|` of the openEHR group `event math function`: the value itself, not a sum of many. */
const ACTUAL = '640';

/** The states in which an action was or is carried out: `245|active|` and `532|completed|`. */
const CARRIED_OUT = new Set(['245', '532']);

/** A list, or nothing. */
function list(value: unknown): readonly unknown[] {
    return Array.isArray(value) ? value : [];
}

/** A `DV_DATE_TIME` as the page writes it, with its bound: an action of unknown time is "< …" (RM 1.2.0 `ACTION.time`). */
function timeText(value: unknown, how: ReadingWords): string {
    const data = node(value);
    const text = at(data, 'value');
    if (!data || text === null) return '';
    return accurate(data, bounded(data, how.when(text)), how.by.magnitude);
}

/** A party as "foetus (Foetus 1)": the relationship to the patient, and the name behind it. */
export function whoText(relationship: string | null, name: string | null): string {
    return relationship && name ? `${relationship} (${name})` : (relationship ?? name ?? '');
}

/** A party by its name, its identifier or its reference, with its relationship to the patient. */
function party(value: unknown, words: EntryWords): string {
    const data = node(value);
    if (!data) return '';
    if (data._type === 'PARTY_SELF') return words.patient;
    const name = at(data, 'name') ?? at(list(data.identifiers)[0], 'id') ?? at(data, 'external_ref', 'id', 'value');
    return whoText(at(data, 'relationship', 'value'), name);
}

/**
 * Whom `subject` names when that is not the patient (RM 1.2.0 `ENTRY.subject`): a foetus, a donor, a
 * family member; else none.
 */
function another(subject: unknown, words: EntryWords): string | null {
    const data = node(subject);
    if (!data || data._type === 'PARTY_SELF') return null;
    const code = node(data.relationship)?.defining_code;
    if (at(code, 'code_string') === SELF && at(code, 'terminology_id', 'value') === 'openehr') return null;
    return fill(words.about, { who: party(data, words) || words.another });
}

/** What an `INTERVAL_EVENT` says of its values: "Mean over 24 hours" (RM 1.2.0 `INTERVAL_EVENT`). */
export function summarisedText(
    summarised: Readonly<{ code: string; text: string | null; width: string | null }>,
    words: EntryWords,
    lasts: (duration: string) => string,
): string {
    const what = words.functions[summarised.code] ?? summarised.text ?? summarised.code;
    return summarised.width === null ? what : fill(words.over, { function: what, width: lasts(summarised.width) });
}

/** The function and the width of an interval event, or none for a point in time. */
function functionOf(event: Node): { code: string; text: string | null; width: string | null } | null {
    const code = at(event, 'math_function', 'defining_code', 'code_string');
    if (code === null) return null;
    return { code, text: at(event, 'math_function', 'value'), width: at(event, 'width', 'value') };
}

/** One participation: who, in which mode and when (RM 1.2.0 `PARTICIPATION`). */
function participation(value: unknown, how: ReadingWords): Line {
    const data = node(value);
    const span = node(data?.time);
    const times = [timeText(span?.lower, how), timeText(span?.upper, how)].filter(Boolean).join(' – ');
    return {
        label: at(data, 'function', 'value') ?? how.words.entry.participant,
        value: party(data?.performer, how.words.entry),
        notes: [at(data, 'mode', 'value') ?? '', times].filter(Boolean),
    };
}

/** Where a system's part of a `FEEDER_AUDIT` says it came from. */
function system(audit: unknown, how: ReadingWords): string {
    const data = node(audit);
    if (!data) return '';
    const words = how.words.entry;
    return [
        at(data, 'system_id'),
        party(data.location, words),
        party(data.provider, words),
        timeText(data.time, how),
        at(data, 'version_id'),
        another(data.subject, words),
    ]
        .filter(Boolean)
        .join(', ');
}

/** The links of a locatable and the systems it came through (RM 1.2.0 `LOCATABLE.links` and `feeder_audit`). */
function provenance(value: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const audit = node(value.feeder_audit);
    const ids = (items: unknown) => list(items).map((item) => at(item, 'id') ?? '');
    const links = list(value.links).map((link) => ({
        label: words.linked,
        value: [at(link, 'meaning', 'value'), at(link, 'target', 'value')].filter(Boolean).join(': '),
        notes: [at(link, 'type', 'value') ?? ''].filter(Boolean),
    }));
    const from = (label: string, of: unknown, items: unknown) => ({
        label,
        value: system(of, how),
        notes: ids(items).filter(Boolean),
    });
    return [
        ...links,
        from(words.source, audit?.originating_system_audit, audit?.originating_system_item_ids),
        from(words.feeder, audit?.feeder_system_audit, audit?.feeder_system_item_ids),
    ].filter((line) => line.value !== '' || line.notes.length > 0);
}

/** `said` as lines, each that says nothing left out. */
function told(said: readonly (readonly [string, string | null, string?])[]): Line[] {
    return said.flatMap(([label, value, stored]) =>
        value ? [{ label, value, notes: [], ...(stored !== undefined && stored !== value && { stored }) }] : [],
    );
}

/** What an action says of the instruction it carries out (RM 1.2.0 `ACTION`, `ISM_TRANSITION`). */
function actionLines(action: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const step = action.ism_transition;
    const code = at(step, 'current_state', 'defining_code', 'code_string');
    const reasons = node(step)?.reason;
    return told([
        [words.time, timeText(action.time, how), at(action.time, 'value') ?? undefined],
        [words.current, words.states[code ?? ''] ?? at(step, 'current_state', 'value')],
        [words.step, at(step, 'careflow_step', 'value')],
        [words.transition, at(step, 'transition', 'value')],
        ...(Array.isArray(reasons) ? reasons : [reasons]).map((reason) => [words.reason, at(reason, 'value')] as const),
        [
            words.order,
            [
                at(action, 'instruction_details', 'instruction_id', 'id', 'value'),
                at(action, 'instruction_details', 'instruction_id', 'path'),
                at(action, 'instruction_details', 'activity_id'),
            ]
                .filter(Boolean)
                .join(' '),
        ],
    ]);
}

/** What a history says of the time its events lie in (RM 1.2.0 `HISTORY`); an origin that is its first event's time says nothing more. */
function historyLines(history: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const lasting = (value: unknown) => {
        const text = at(value, 'value');
        return text === null ? null : how.lasts(text);
    };
    const same = list(history.events).some((event) => at(event, 'time', 'value') === at(history.origin, 'value'));
    return told([
        [words.origin, same ? null : timeText(history.origin, how), at(history.origin, 'value') ?? undefined],
        [words.period, lasting(history.period)],
        [words.duration, lasting(history.duration)],
    ]);
}

/** When an event was, and for an interval what its values sum up (RM 1.2.0 `EVENT`, `INTERVAL_EVENT`). */
function eventLines(event: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const of = functionOf(event);
    const count = event.sample_count;
    return told([
        [
            nameOf(event) ?? words.time,
            [
                timeText(event.time, how),
                of === null ? '' : summarisedText(of, words, how.lasts),
                typeof count === 'number' ? fill(words.samples, { count: how.by.magnitude(count, 0) }) : '',
            ]
                .filter(Boolean)
                .join(' · '),
            at(event, 'time', 'value') ?? undefined,
        ],
    ]);
}

/** What the structure `here` says of its values, before them. */
function headLines(here: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    if ('ism_transition' in here) return actionLines(here, how);
    if ('narrative' in here)
        return told([
            [words.narrative, valueText(here.narrative, how.by)],
            [words.expiry, timeText(here.expiry_time, how), at(here.expiry_time, 'value') ?? undefined],
            [words.workflow, valueText(here.wf_definition, how.by)],
        ]);
    if ('time_asserted' in here)
        return told([
            [words.asserted, timeText(here.time_asserted, how), at(here.time_asserted, 'value') ?? undefined],
        ]);
    if ('action_archetype_id' in here) return told([[words.timing, valueText(here.timing, how.by)]]);
    if ('events' in here || 'origin' in here) return historyLines(here, how);
    if ('data' in here && 'time' in here) return eventLines(here, how);
    return [];
}

/** What every entry says beside its values: whose it is, who gave it and by what guideline (RM 1.2.0 `ENTRY`, `CARE_ENTRY`). */
function entryLines(entry: Node, language: string | null, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const reference = (value: unknown) => at(value, 'id', 'value');
    const own = at(entry, 'language', 'code_string');
    return [
        ...told([
            [words.subject, another(entry.subject, words)],
            [words.provider, party(entry.provider, words)],
        ]),
        ...list(entry.other_participations).map((one) => participation(one, how)),
        ...told([
            [words.guideline, reference(entry.guideline_id)],
            [words.workflow, reference(entry.workflow_id)],
            [words.entryLanguage, own?.toLowerCase() === language?.toLowerCase() ? null : own],
        ]),
    ];
}

/** What a reader must know of `entry` before its values. */
function warningsOf(entry: Node, words: EntryWords): string[] {
    const state = node(entry.ism_transition)?.current_state;
    const code = at(state, 'defining_code', 'code_string');
    return [
        another(entry.subject, words),
        code === null || CARRIED_OUT.has(code) ? null : (words.states[code] ?? at(state, 'value')),
    ].filter((warning): warning is string => warning !== null);
}

/** The attributes read on their own, so the walk to the elements leaves them. */
const TOLD = new Set(['name', 'archetype_details', 'feeder_audit', 'links', 'subject', 'provider', 'ism_transition']);

/**
 * Every element below `value`, each labelled with the names that lead to it, and with `of`, what the
 * interval it lies in says of it.
 */
function lines(value: unknown, trail: string[], how: ReadingWords, out: Line[], of: string[] = []): void {
    if (Array.isArray(value)) {
        for (const item of value) lines(item, trail, how, out, of);
        return;
    }
    const here = node(value);
    if (!here) return;
    if (here._type === 'ELEMENT') {
        const label = [...trail, nameOf(here) ?? ''].filter(Boolean).join(' › ');
        const isNull = node(here.value) === null;
        out.push({
            label,
            value: isNull ? absence(here, how.words) : valueText(here.value, how.by),
            ...storedAs(here.value, how),
            ...imageOf(here.value),
            notes: [
                ...of,
                ...(isNull ? [] : valueNotes(here.value, how.words, how.by)),
                ...provenance(here, how).map((line) => [`${line.label}: ${line.value}`, ...line.notes].join(', ')),
            ],
        });
        return;
    }
    const words = how.words.entry;
    const named = here._type === 'CLUSTER' || 'action_archetype_id' in here;
    const next = named ? [...trail, nameOf(here) ?? ''] : trail;
    const interval = functionOf(here);
    const within = interval === null || interval.code === ACTUAL ? of : [summarisedText(interval, words, how.lasts)];
    for (const line of [...headLines(here, how), ...provenance(here, how)])
        out.push({ ...line, label: [...next, line.label].filter(Boolean).join(' › ') });
    const parts: Readonly<Record<string, string>> = {
        state: words.state,
        protocol: words.protocol,
        summary: words.summary,
        wf_details: words.workflow,
    };
    for (const [key, child] of Object.entries(here)) {
        if (TOLD.has(key)) continue;
        const part = parts[key];
        lines(child, part === undefined ? next : [...next, part], how, out, within);
    }
}

/** What stands in the content list `items` below the sections named `within`, as nested as it is stored. */
function contentOf(items: unknown, within: string[], language: string | null, how: ReadingWords): Content[] {
    return list(items).flatMap((item): Content[] => {
        const here = node(item);
        if (!here) return [];
        const title = nameOf(here) ?? '';
        if (here._type === 'SECTION') {
            const content = contentOf(here.items, [...within, title], language, how);
            return [{ section: { title, within, lines: provenance(here, how), content } }];
        }
        const found: Line[] = entryLines(here, language, how);
        lines(here, [], how, found);
        const warnings = warningsOf(here, how.words.entry);
        return [{ entry: { title, archetype: archetypeOf(here), lines: found, warnings, within } }];
    });
}

/** Every entry of `content`, a section's own among them. */
function entriesOf(content: readonly Content[]): Entry[] {
    return content.flatMap((one) => (one.section ? entriesOf(one.section.content) : [one.entry]));
}

/** Every line of `content`, a section's own among them, each with the names of what holds it. */
function linesOf(content: readonly Content[]): (readonly [string, Line])[] {
    const under = (names: readonly string[], line: Line) =>
        [[...names, line.label].filter(Boolean).join(' › '), line] as const;
    return content.flatMap((one) =>
        one.section
            ? [
                  ...one.section.lines.map((line) => under([...one.section.within, one.section.title], line)),
                  ...linesOf(one.section.content),
              ]
            : one.entry.lines.map((line) => under([...(one.entry.within ?? []), one.entry.title], line)),
    );
}

/** What the composition says of the encounter it records (RM 1.2.0 `COMPOSITION`, `EVENT_CONTEXT`). */
function contextLines(composition: Node, how: ReadingWords): Line[] {
    const words = how.words.entry;
    const context = node(composition.context);
    const other: Line[] = [];
    lines(context?.other_context, [], how, other);
    return [
        ...told([
            [words.setting, at(context, 'setting', 'value')],
            [words.facility, party(context?.health_care_facility, words)],
            [words.location, at(context, 'location')],
            [words.composer, party(composition.composer, words)],
            [words.start, timeText(context?.start_time, how), at(context, 'start_time', 'value') ?? undefined],
            [words.end, timeText(context?.end_time, how), at(context, 'end_time', 'value') ?? undefined],
            [words.entryLanguage, at(composition, 'language', 'code_string')],
            [words.territory, at(composition, 'territory', 'code_string')],
        ]),
        ...list(context?.participations).map((one) => participation(one, how)),
        ...other,
        ...provenance(composition, how),
    ];
}

/** The reading of the canonical JSON `document`, its values written as `how` says. */
export function readComposition(document: string, how: ReadingWords): Reading {
    const composition = node(JSON.parse(document)) ?? {};
    const content = contentOf(composition.content, [], at(composition, 'language', 'code_string'), how);
    const entries = entriesOf(content);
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
        context: contextLines(composition, how),
        content,
        entries,
        archetypes: [...new Set(entries.map((entry) => entry.archetype).filter((id): id is string => id !== null))],
    };
}

/** The lines of the canonical JSON `document` of an `ITEM_STRUCTURE`. */
export function readStructure(document: string, how: ReadingWords): Line[] {
    const found: Line[] = [];
    lines(JSON.parse(document), [], how, found);
    return found;
}

/** One row of a comparison: a label with its value before and after, either absent. */
export type Change = { label: string; before: string | null; after: string | null };

/** A line as a comparison holds it: its text, and what is stored where the page writes that otherwise. */
type Told = Readonly<{ text: string; stored: string | undefined }>;

/**
 * The lines of `before` and `after` side by side, in the order they first appear. A label that
 * repeats, such as the value of each event of one observation, is numbered, so none hides another. It
 * opens with the sections around its entry, so an entry filed under another heading is a change.
 * What the composition says of its encounter follows, where it changed. Two texts that read the same
 * and are stored otherwise, such as `Z` for `+00:00`, stand with what is stored.
 */
export function compare(before: Reading | null, after: Reading): Change[] {
    const flat = (said: readonly (readonly [string, Line])[]) => {
        const values = new Map<string, Told>();
        const seen = new Map<string, number>();
        for (const [label, line] of said) {
            const nth = (seen.get(label) ?? 0) + 1;
            seen.set(label, nth);
            values.set(nth === 1 ? label : `${label} (${String(nth)})`, {
                text: [line.value, ...line.notes].join(' · '),
                stored: line.stored,
            });
        }
        return values;
    };
    const beside = (left: Map<string, Told>, right: Map<string, Told>) =>
        [...new Set([...left.keys(), ...right.keys()])].map((label) => {
            const [old, now] = [left.get(label), right.get(label)];
            const alike = old !== undefined && old.text === now?.text && old.stored !== now.stored;
            const text = (told: Told | undefined) =>
                told === undefined ? null : alike ? `${told.text} (${told.stored ?? told.text})` : told.text;
            return { label, before: text(old), after: text(now) };
        });
    const content = (reading: Reading | null) => flat(linesOf(reading?.content ?? []));
    const context = (reading: Reading | null) =>
        flat((reading?.context ?? []).map((line) => [line.label, line] as const));
    return [
        ...beside(content(before), content(after)),
        ...beside(context(before), context(after)).filter((change) => change.before !== change.after),
    ];
}
