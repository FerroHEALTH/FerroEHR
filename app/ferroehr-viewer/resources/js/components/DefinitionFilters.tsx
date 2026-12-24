// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DataTableFacet } from '@ferrohealth/ui';

import type { Adl } from '@/types/view';

/** What a list of templates or archetypes is narrowed to. */
export type DefinitionFilter = { adl: Adl | null; inUse: boolean | null };

/** The filters of a list of templates or archetypes: one ADL release, and in use or not. */
export function DefinitionFilters({
    filter,
    words,
    onChange,
}: Readonly<{
    filter: DefinitionFilter;
    words: { adl: string; inUse: string; used: string; unused: string; clearFilter: string };
    onChange: (filter: DefinitionFilter) => void;
}>) {
    const { adl, inUse } = filter;
    const use = inUse === null ? null : inUse ? 'yes' : 'no';
    // Each filter keeps one value, so the newest choice replaces the last.
    const chosen = (selected: readonly string[], was: string | null) => selected.find((value) => value !== was) ?? null;
    return (
        <>
            <DataTableFacet
                title={words.adl}
                options={[
                    { value: '1.4', label: 'ADL 1.4' },
                    { value: '2', label: 'ADL 2' },
                ]}
                selected={adl ? [adl] : []}
                onChange={(selected) => onChange({ adl: chosen(selected, adl) as Adl | null, inUse })}
                clearLabel={words.clearFilter}
            />
            <DataTableFacet
                title={words.inUse}
                options={[
                    { value: 'yes', label: words.used },
                    { value: 'no', label: words.unused },
                ]}
                selected={use === null ? [] : [use]}
                onChange={(selected) => {
                    const next = chosen(selected, use);
                    onChange({ adl, inUse: next === null ? null : next === 'yes' });
                }}
                clearLabel={words.clearFilter}
            />
        </>
    );
}
