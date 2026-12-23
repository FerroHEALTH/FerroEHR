// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The address of the archetype `id`, or of its `file`. */
export function archetypeHref(id: string, file?: 'download'): string {
    const page = `/archetypes/${encodeURIComponent(id)}`;
    return file === undefined ? page : `${page}/${file}`;
}

/** A lifecycle state in the reader's words, or as the archetype writes it when it is no known state. */
export function lifecycleText(state: string, words: Record<string, string>): string {
    return words[state.toLowerCase()] ?? state;
}

/** The names of the terminologies archetypes bind to, as their owners write them. */
const TERMINOLOGIES: Record<string, string> = { 'SNOMED-CT': 'SNOMED CT', SNOMED_CT: 'SNOMED CT' };

/** The name of the terminology `id`. */
export function terminologyName(id: string): string {
    return TERMINOLOGIES[id.toUpperCase()] ?? id;
}

/** What the browser reads from an archetype file before it is uploaded. */
export type ArchetypePreview = {
    archetypeId: string | null;
    concept: string | null;
    lifecycle: string | null;
    parent: string | null;
    languages: string[];
};

/**
 * What an ADL source says of itself: its id after the `archetype` header, its parent after
 * `specialise`, its lifecycle state, its languages with the original one first, and the text of
 * its concept code in the original language. Nothing is uploaded or validated here; the CDR does
 * that.
 */
export function previewArchetype(text: string): ArchetypePreview {
    const archetypeId = /^\uFEFF?\s*archetype\b[^\n]*\n\s*(\S+)/.exec(text)?.[1] ?? null;
    const parent = /^\s*speciali[sz]e\s+(\S+)/m.exec(text)?.[1] ?? null;
    const lifecycle = /\blifecycle_state\s*=\s*<\s*"([^"]*)"/.exec(text)?.[1] ?? null;
    const original = /\boriginal_language\s*=\s*<\s*\[[^\]:]*::([^\]]+)\]/.exec(text)?.[1] ?? null;
    const terms = /^\s*(?:ontology|terminology)\s*$/m.exec(text);
    const terminology = terms ? text.slice(terms.index) : '';
    // ADL 1.4 names the concept code in its own section, ADL 2 as the root node's id.
    const code =
        /^\s*concept\s+\[([^\]]+)\]/m.exec(text)?.[1] ?? /^\s*definition\s+[A-Z_]+\[([^\]]+)\]/m.exec(text)?.[1];
    const inOriginal =
        original === null ? '' : terminology.slice(Math.max(0, terminology.indexOf(`["${original}"] = <`)));
    const at = code === undefined ? -1 : inOriginal.indexOf(`["${code}"] = <`);
    const concept = at === -1 ? null : (/\btext\s*=\s*<\s*"([^"]*)"/.exec(inOriginal.slice(at))?.[1] ?? null);
    const translated = [...text.matchAll(/\blanguage\s*=\s*<\s*\[[^\]:]*::([^\]]+)\]/g)].map((match) => match[1] ?? '');
    const languages = [...new Set([...(original === null ? [] : [original]), ...translated])];
    return { archetypeId, concept, lifecycle, parent, languages };
}
