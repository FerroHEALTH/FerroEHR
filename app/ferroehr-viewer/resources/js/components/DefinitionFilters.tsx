// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DataTableFacet } from '@ferrohealth/ui';

import type { Adl } from '@/types/view';

/** The one value a filter keeps of `selected`: the newest choice, which replaces `was`. */
const chosen = (selected: readonly string[], was: string | null) => selected.find((value) => value !== was) ?? null;

/** What the list of templates is narrowed to. */
export type DefinitionFilter = { adl: Adl | null; inUse: boolean | null };

/** The filter of a list of templates or archetypes by their ADL release. */
export function AdlFilter({
    adl,
    words,
    onChange,
}: Readonly<{ adl: Adl | null; words: { adl: string; clearFilter: string }; onChange: (adl: Adl | null) => void }>) {
    return (
        <DataTableFacet
            title={words.adl}
            options={[
                { value: '1.4', label: 'ADL 1.4' },
                { value: '2', label: 'ADL 2' },
            ]}
            selected={adl ? [adl] : []}
            onChange={(selected) => onChange(chosen(selected, adl) as Adl | null)}
            clearLabel={words.clearFilter}
        />
    );
}

/** The filters of the list of templates: one ADL release, and in use or not. */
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
    return (
        <>
            <AdlFilter adl={adl} words={words} onChange={(next) => onChange({ adl: next, inUse })} />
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
