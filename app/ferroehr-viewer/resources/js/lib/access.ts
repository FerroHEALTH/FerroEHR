// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import type { AccessDirective, ScopeFacet } from '@/types/view';

/** The words a directive's row draws, shared by the access page and its edit form. */
export function useDirectiveWords() {
    const t = useViewerMessages().access;
    const { written } = useRecorded();
    const scopes = (list: ScopeFacet[][], empty: string) =>
        list.length === 0
            ? empty
            : list
                  .map((facets) =>
                      facets
                          .map((facet) =>
                              facet.kind === 'party'
                                  ? (t.facets.party ?? '')
                                  : `${t.facets[facet.kind] ?? facet.kind}: ${facet.values.join(', ')}`,
                          )
                          .join(' · '),
                  )
                  .join('; ');
    const names = (directive: AccessDirective) =>
        [
            scopes(directive.names, t.everyone),
            directive.purposes.length > 0 ? fill(t.purposes, { purposes: directive.purposes.join(', ') }) : null,
        ]
            .filter((part): part is string => part !== null)
            .join(' · ');
    const period = (directive: Pick<AccessDirective, 'from' | 'until'>) => {
        if (directive.from === null) return directive.until === null ? t.always : written(directive.until);
        return directive.until === null
            ? fill(t.from, { from: written(directive.from) })
            : fill(t.span, { from: written(directive.from), until: written(directive.until) });
    };
    return {
        covers: (directive: AccessDirective) => scopes(directive.covers, t.wholeRecord),
        names,
        period,
        kind: (kind: string) => t.kinds[kind] ?? kind,
        effect: (effect: string) => t.effects[effect] ?? effect,
    };
}
