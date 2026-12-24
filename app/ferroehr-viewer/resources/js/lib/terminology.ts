// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The code systems a page offers by name; any other is typed as its URL. */
export const CODE_SYSTEMS: readonly { id: string; name: string }[] = [
    { id: 'openehr', name: 'openEHR' },
    { id: 'http://snomed.info/sct', name: 'SNOMED CT' },
    { id: 'http://loinc.org', name: 'LOINC' },
];

/** The name of the code system `id`, or its id when it has none here. */
export function systemName(id: string): string {
    return CODE_SYSTEMS.find((system) => system.id === id)?.name ?? id;
}

/** The address of the look-up of `code` in `system`. */
export function lookUpHref(system: string, code: string): string {
    return `/terminology?${new URLSearchParams({ system, code }).toString()}`;
}

/** The address of the hierarchy around `code` of `system`. */
export function hierarchyHref(system: string, code: string): string {
    return `/terminology/hierarchy?${new URLSearchParams({ system, code }).toString()}`;
}
