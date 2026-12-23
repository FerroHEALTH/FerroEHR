// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { useDirectiveWords } from '@/lib/access';
import { fill } from '@/lib/format';
import type { AccessDirective, DataChoices, DocumentKind, MarkChoice } from '@/types/view';

/** A party a new directive names or leaves out, with the name the search gave. */
export type DirectiveParty = { uid: string; kind: string; name: string };

/** What a new directive covers. */
export type DirectiveCovers = 'record' | 'documents' | 'kinds' | 'categories' | 'sensitivities';

/** One row of the form (`handlers::access_settings::DirectiveInput`): a kept directive by its place, or a new one. */
export type DirectiveRow = {
    kept?: number;
    name: string;
    kind?: string;
    effect?: string;
    covers?: DirectiveCovers;
    documents?: string[];
    kinds?: string[];
    categories?: string[];
    sensitivities?: string[];
    storedFrom?: string;
    storedUntil?: string;
    names?: DirectiveParty[];
    except?: DirectiveParty[];
    from?: string;
    until?: string;
    emergency: boolean;
};

/** Whether a directive of `kind` must deny (`Restriction_denies`, `Opt_out_denies_whole_record`). */
export const denies = (kind: string | undefined) => kind === 'restriction' || kind === 'opt_out';

/** What the server reads of a new directive: a party without its name, and no empty day. */
export function posted(row: DirectiveRow) {
    const party = ({ uid, kind }: DirectiveParty) => ({ uid, kind });
    return {
        ...row,
        names: row.names?.map(party),
        except: row.except?.map(party),
        storedFrom: row.storedFrom || undefined,
        storedUntil: row.storedUntil || undefined,
        from: row.from || undefined,
        until: row.until || undefined,
    };
}

/**
 * The sentences that say what a change of the settings does, before it is committed: who no longer
 * sees what, what an emergency still opens, and which stored directives stop to apply. They follow the
 * draft access control package's decision procedure: a restriction reads as absent, any other denial is
 * told to the caller, and a permit lifts no denial.
 */
export function useConsequences(documents: MarkChoice[], kinds: DocumentKind[], data: DataChoices) {
    const t = useViewerMessages().directive;
    const words = useDirectiveWords();
    const { date, number } = useFormat();
    const list = (parts: string[]) => parts.join(', ');
    /** What `row` chose that the CDR counts, null where it covers the record or single documents. */
    const chosenOf = (row: DirectiveRow): { name: string; held: number }[] | null => {
        if (row.covers === 'kinds') return kinds.filter((one) => row.kinds?.includes(one.id));
        if (row.covers !== 'categories' && row.covers !== 'sensitivities') return null;
        const ids = row[row.covers];
        return data[row.covers]
            .filter((one) => ids?.includes(one.id))
            .map((one) => ({ name: words.data(one), held: one.held }));
    };
    const what = (row: DirectiveRow) => {
        const stored = [
            row.storedFrom ? fill(t.storedFrom, { from: date(row.storedFrom) }) : '',
            row.storedUntil ? fill(t.storedUntil, { until: date(row.storedUntil) }) : '',
        ].join('');
        if (row.covers === 'documents') {
            const named = documents.filter((one) => row.documents?.includes(one.voId)).map((one) => one.name);
            return fill(t.theDocuments, { documents: list(named) }) + stored;
        }
        const chosen = chosenOf(row);
        if (chosen) {
            const named = list(chosen.map((one) => fill(t.kindNow, { kind: one.name, count: number(one.held) })));
            return fill((row.covers && t.theChosen[row.covers]) ?? t.theRecord, { chosen: named }) + stored;
        }
        return t.theRecord + stored;
    };
    const added = (row: DirectiveRow): string[] => {
        const deny = row.effect === 'deny';
        const names = list((row.names ?? []).map((party) => party.name));
        const covers = what(row);
        const kind = row.kind ?? '';
        const sentence = () => {
            if (kind === 'opt_out') return t.optOut;
            if (kind === 'restriction') return fill(t.hides, { who: names || t.professionals, what: covers });
            if (kind === 'delegation')
                return fill(deny ? t.delegationDenies : t.delegationPermits, {
                    who: names || t.representatives,
                    what: covers,
                });
            return fill(deny ? t.refuses : t.permits, { who: names || t.everyone, what: covers });
        };
        const except = list((row.except ?? []).map((party) => party.name));
        const none = chosenOf(row)?.every((one) => one.held === 0) ?? false;
        return [
            sentence(),
            except ? fill(t.exceptLine, { who: except }) : null,
            none ? t.coversNone : null,
            row.from ? fill(t.starts, { from: date(row.from) }) : null,
            row.until ? fill(t.ends, { until: date(row.until) }) : null,
            deny ? (row.emergency ? t.emergencyOpens : t.emergencyHolds) : null,
        ].filter((line): line is string => line !== null);
    };
    return (stored: AccessDirective[], rows: DirectiveRow[]) => {
        const kept = new Map(rows.flatMap((row) => (row.kept === undefined ? [] : [[row.kept, row] as const])));
        const fresh = rows.filter((row) => row.kept === undefined);
        return {
            changes: [
                ...fresh.map((row) => ({ name: row.name, lines: added(row) })),
                ...stored.flatMap((directive, at) => {
                    const row = kept.get(at);
                    if (row === undefined) return [{ name: directive.name, lines: [t.removed] }];
                    if (directive.effect !== 'deny' || row.emergency === directive.emergency) return [];
                    return [{ name: row.name, lines: [row.emergency ? t.emergencyOpens : t.emergencyHolds] }];
                }),
            ],
            /** Whether the person has to hear that hiding data can affect their care (EHDS Art. 8). */
            hides: fresh.some((row) => row.kind === 'restriction'),
        };
    };
}
