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
