// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import type { LogAccessor, LogCoded, LogReached } from '@/types/view';

/** The most items a row names before it counts the rest. */
const NAMED = 2;

/**
 * The words the access log pages draw a record in: a term of the draft package's groups in the
 * user's language, or its rubric when the catalog does not know it.
 */
export function useLogWords() {
    const t = useViewerMessages().accessLog;
    const locale = useLocale();
    const term = (words: Record<string, string>, coded: LogCoded) => words[coded.code] ?? coded.rubric;
    const item = (reached: LogReached) => {
        const type = reached.rmType ? (t.types[reached.rmType] ?? reached.rmType) : null;
        const named = reached.template ?? type ?? '';
        return reached.delivered ? named : `${named} (${t.withheld})`;
    };
    return {
        action: (coded: LogCoded) => term(t.actions, coded),
        outcome: (coded: LogCoded) => term(t.outcomes, coded),
        kind: (coded: LogCoded) => term(t.kinds, coded),
        type: (rmType: string | null) => (rmType ? (t.types[rmType] ?? rmType) : null),
        /** The accessor's name, the person, their login, or why a party the log refers to has no name. */
        who: (accessor: LogAccessor) => {
            if (accessor.isSubject) return t.person;
            if (accessor.name) return accessor.name;
            if (accessor.login) return fill(t.unbound, { login: accessor.login });
            return t.unnamed[accessor.unnamed ?? 'hidden'];
        },
        /** The accessor's kind with their roles and organisation. */
        standing: (accessor: LogAccessor) =>
            [term(t.kinds, accessor.kind), ...accessor.roles, accessor.provider]
                .filter((part): part is string => part !== null && part !== '')
                .join(', '),
        /** The items an access reached, the first few by name and the rest counted. */
        reached: (items: LogReached[]) => {
            if (items.some((reached) => reached.rmType === 'EHR')) return t.whole;
            const names = items.slice(0, NAMED).map(item);
            const rest = items.length - NAMED;
            return rest > 0 ? `${names.join(', ')}, ${counted(locale, rest, t.more, String(rest))}` : names.join(', ');
        },
    };
}
