// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat, useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import type { AccessDirective, ScopeFacet } from '@/types/view';

/** A directive that limits nothing, which a form's new row fills in. */
export const openDirective: AccessDirective = {
    name: '',
    kind: '',
    effect: '',
    covers: [],
    names: [],
    operations: [],
    purposes: [],
    from: null,
    until: null,
    emergency: false,
    exceptions: [],
    undrawn: [],
};

/** `lines` with each repeated one written once, its count behind it. */
export function once(lines: readonly string[]): string[] {
    const counts = new Map<string, number>();
    for (const line of lines) counts.set(line, (counts.get(line) ?? 0) + 1);
    return [...counts].map(([line, count]) => (count > 1 ? `${line} (${count})` : line));
}

/**
 * An access directive in words, for every page that shows one: the access policy, its edit form, and
 * a record's access settings with theirs. A scope says every attribute it sets, joined by "and",
 * since a caller or the data have to match them all.
 */
export function useDirectiveWords() {
    const t = useViewerMessages().access;
    const locale = useLocale();
    const { number } = useFormat();
    const { written } = useRecorded();
    const period = ({ from, until }: Readonly<{ from: string | null; until: string | null }>) => {
        if (from === null) return until === null ? t.always : fill(t.until, { until: written(until) });
        return until === null
            ? fill(t.from, { from: written(from) })
            : fill(t.span, { from: written(from), until: written(until) });
    };
    const facet = ({ kind, values }: ScopeFacet) => {
        const [first = ''] = values;
        if (kind === 'party') return t.party;
        if (kind === 'objects') return counted(locale, Number(first), t.objects, number(Number(first)));
        if (kind === 'recorded') {
            const [from, until] = first.split('/');
            return fill(t.recorded, { period: period({ from: from || null, until: until || null }) });
        }
        return fill(t.facets[kind] ?? `${kind} {value}`, { value: values.join(t.or) });
    };
    /** One scope: every attribute it sets. */
    const scope = (facets: readonly ScopeFacet[]) => facets.map(facet).join(t.and);
    /** The scopes of a list, any one of which is enough, or `every` for a list that limits nothing. */
    const scopes = (list: readonly ScopeFacet[][], every: string) =>
        list.length === 0 ? every : once(list.map(scope)).join('; ');
    const operations = ({ operations: codes }: Pick<AccessDirective, 'operations'>) =>
        codes.length === 0 ? t.everyOperation : codes.map((code) => t.operationWords[code] ?? code).join(', ');
    const purposes = ({ purposes: texts }: Pick<AccessDirective, 'purposes'>) =>
        texts.length === 0 ? t.everyPurpose : texts.join(', ');
    const covers = (directive: AccessDirective) => scopes(directive.covers, t.wholeRecord);
    const callers = (directive: AccessDirective) => scopes(directive.names, t.everyone);
    const effect = (code: string) => t.effects[code] ?? code;
    /** An exception in one line, what it leaves open left out, with the exceptions inside it. */
    const exception = (directive: AccessDirective): string => {
        const limits = [
            callers(directive),
            covers(directive),
            directive.operations.length === 0 ? null : operations(directive),
            directive.purposes.length === 0 ? null : fill(t.purposes, { purposes: directive.purposes.join(', ') }),
            directive.from === null && directive.until === null ? null : period(directive),
            ...directive.exceptions.map((inner) => fill(t.except, { exception: exception(inner) })),
        ];
        return `${directive.name}: ${[effect(directive.effect), ...limits].filter((part) => part !== null).join(' · ')}`;
    };
    return {
        scope,
        scopes,
        covers,
        callers,
        operations,
        purposes,
        period,
        exceptions: (directive: AccessDirective) => directive.exceptions.map(exception),
        undrawn: (directive: AccessDirective) =>
            directive.undrawn.map((attribute) => t.attributes[attribute] ?? attribute).join(', '),
        kind: (kind: string) => t.kinds[kind] ?? kind,
        effect,
    };
}
