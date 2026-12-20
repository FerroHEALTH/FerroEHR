// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The reading of a composition's canonical JSON (openEHR ITS-JSON, RM 1.2.0): its context and each
// entry with the elements it records, by template path. The server checked the document against the
// RM types before it sent it; this file only reads it.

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

/** A data value as text, by its RM type (RM 1.2.0 data types). */
export function valueText(value: unknown): string {
    const data = node(value);
    if (!data) return '';
    switch (data._type) {
        case 'DV_QUANTITY':
            return [at(data, 'magnitude'), at(data, 'units')].filter(Boolean).join(' ');
        case 'DV_COUNT':
            return at(data, 'magnitude') ?? '';
        case 'DV_PROPORTION':
            return `${at(data, 'numerator') ?? ''}/${at(data, 'denominator') ?? ''}`;
        case 'DV_ORDINAL':
        case 'DV_SCALE':
            return [at(data, 'value'), at(data, 'symbol', 'value')].filter(Boolean).join(' ');
        case 'DV_BOOLEAN':
            return at(data, 'value') ?? '';
        case 'DV_IDENTIFIER':
            return at(data, 'id') ?? '';
        case 'DV_MULTIMEDIA':
        case 'DV_PARSABLE':
            return at(data, 'media_type', 'code_string') ?? at(data, 'formalism') ?? at(data, '_type') ?? '';
        case 'DV_INTERVAL':
            return `${valueText(data.lower)} – ${valueText(data.upper)}`.trim();
        default:
            return at(data, 'value') ?? at(data, '_type') ?? '';
    }
}

/** Every element below `value`, each labelled with the cluster names that lead to it. */
function lines(value: unknown, trail: string[], out: Line[]): void {
    if (Array.isArray(value)) {
        for (const item of value) lines(item, trail, out);
        return;
    }
    const here = node(value);
    if (!here) return;
    if (here._type === 'ELEMENT') {
        const label = [...trail, nameOf(here) ?? ''].filter(Boolean).join(' › ');
        const shown = here.value !== undefined ? valueText(here.value) : (at(here, 'null_flavour', 'value') ?? '');
        out.push({ label, value: shown });
        return;
    }
    const next = here._type === 'CLUSTER' ? [...trail, nameOf(here) ?? ''] : trail;
    for (const [key, child] of Object.entries(here)) {
        if (key === 'name' || key === 'archetype_details' || key === 'feeder_audit' || key === 'subject') continue;
        lines(child, next, out);
    }
}

/** The entries of a content list, a section's own entries among them. */
function entries(content: unknown, out: Entry[]): void {
    if (!Array.isArray(content)) return;
    for (const item of content) {
        const here = node(item);
        if (!here) continue;
        if (here._type === 'SECTION') {
            entries(here.items, out);
            continue;
        }
        const found: Line[] = [];
        lines(here, [], found);
        out.push({ title: nameOf(here) ?? '', archetype: archetypeOf(here), lines: found });
    }
}

/** The reading of the canonical JSON `document`. */
export function readComposition(document: string): Reading {
    const composition = node(JSON.parse(document)) ?? {};
    const content: Entry[] = [];
    entries(composition.content, content);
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

/** The lines of `before` and `after` side by side, in the order they first appear. */
export function compare(before: Reading | null, after: Reading): Change[] {
    const flat = (reading: Reading | null) =>
        new Map(
            (reading?.entries ?? []).flatMap((entry) =>
                entry.lines.map((line) => [`${entry.title} › ${line.label}`, line.value] as const),
            ),
        );
    const left = flat(before);
    const right = flat(after);
    const labels = [...new Set([...left.keys(), ...right.keys()])];
    return labels.map((label) => ({ label, before: left.get(label) ?? null, after: right.get(label) ?? null }));
}
