// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { AccessDirective, DataChoice, ScopeFacet } from '@/types/view';

/** The words a directive's row draws, shared by the access page and its edit form. */
export function useDirectiveWords() {
    const t = useViewerMessages().access;
    const { moment } = useFormat();
    const part = (facet: ScopeFacet) => {
        const [first = '', last = ''] = facet.values;
        switch (facet.kind) {
            case 'party':
                return first || (t.facets.party ?? '');
            case 'unnamed':
                return fill(t.unnamed, { count: first });
            case 'recorded':
                return [
                    first ? fill(t.storedSince, { from: moment(first) }) : null,
                    last ? fill(t.storedBefore, { until: moment(last) }) : null,
                ]
                    .filter((bound) => bound !== null)
                    .join(', ');
            case 'categories':
                return `${t.facets.categories}: ${facet.values.map((one) => t.categories[one] ?? one).join(', ')}`;
            default:
                return `${t.facets[facet.kind] ?? facet.kind}: ${facet.values.join(', ')}`;
        }
    };
    const scopes = (list: ScopeFacet[][], empty: string) =>
        list.length === 0 ? empty : list.map((facets) => facets.map(part).join(' · ')).join('; ');
    const purposes = (list: string[]) => (list.length > 0 ? fill(t.purposes, { purposes: list.join(', ') }) : null);
    const except = (directive: AccessDirective) =>
        directive.except.map((exception) =>
            fill(t.exceptFor, {
                who: [
                    exception.names.length > 0 ? scopes(exception.names, '') : null,
                    exception.covers.length > 0 ? scopes(exception.covers, '') : null,
                    purposes(exception.purposes),
                ]
                    .filter((one): one is string => one !== null)
                    .join(' · '),
            }),
        );
    const names = (directive: AccessDirective) =>
        [
            scopes(directive.names, t.everyone),
            purposes(directive.purposes),
            directive.operations.length > 0
                ? fill(t.onlyTo, { operations: directive.operations.map((one) => t.operations[one] ?? one).join(', ') })
                : null,
            ...except(directive),
        ]
            .filter((one): one is string => one !== null)
            .join(' · ');
    const period = (directive: Pick<AccessDirective, 'from' | 'until'>) => {
        if (directive.from === null) return directive.until === null ? t.always : moment(directive.until);
        return directive.until === null
            ? fill(t.from, { from: moment(directive.from) })
            : fill(t.span, { from: moment(directive.from), until: moment(directive.until) });
    };
    return {
        covers: (directive: AccessDirective) => scopes(directive.covers, t.wholeRecord),
        names,
        period,
        /** A category by its name in the page's language, a sensitivity by the access policy's, else the code. */
        data: (choice: Pick<DataChoice, 'code' | 'name'>) => choice.name ?? t.categories[choice.code] ?? choice.code,
        kind: (kind: string) => t.kinds[kind] ?? kind,
        effect: (effect: string) => t.effects[effect] ?? effect,
    };
}
