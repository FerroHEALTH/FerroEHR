// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DefinitionList } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { compositionHref, recordHref } from '@/lib/ehr';
import { useRecorded } from '@/lib/use-recorded';

/** What a legal mark covers (`views::marks::Covers`). */
export type MarkCovers =
    | { kind: 'whole' }
    | { kind: 'object'; voId: string; name: string | null; uid: string | null; start: string | null };

/** The page of a marked composition: its listed version, or its newest one when the record lists none. */
function markedHref(ehrId: string, covers: Extract<MarkCovers, { kind: 'object' }>): string {
    return covers.uid === null
        ? `${recordHref(ehrId, 'compositions')}/${covers.voId}/latest`
        : compositionHref(ehrId, covers.uid);
}

/**
 * What a row of a register covers, so that no two rows look the same: the composition by its name,
 * its day and its id, or by its whole id beside `unnamed` when the record does not list it.
 */
export function MarkedComposition({
    ehrId,
    covers,
    unnamed,
}: Readonly<{ ehrId: string; covers: MarkCovers; unnamed: string }>) {
    const t = useViewerMessages().legalMarks;
    const { day } = useRecorded();
    if (covers.kind === 'whole') return t.whole;
    const link = 'decoration-border underline underline-offset-[3px]';
    return (
        <span className="flex min-w-0 flex-col">
            {covers.name === null ? (
                <span>{unnamed}</span>
            ) : (
                <Link href={markedHref(ehrId, covers)} className={`${link} font-medium`}>
                    {covers.name}
                </Link>
            )}
            <span className="text-muted-foreground text-xs">
                {covers.start === null ? null : `${day(covers.start)} · `}
                {covers.name === null ? (
                    <Link href={markedHref(ehrId, covers)} className={link}>
                        <code className="font-mono break-all">{covers.voId}</code>
                    </Link>
                ) : (
                    <code className="font-mono" title={covers.voId}>
                        {covers.voId.slice(0, 8)}…
                    </code>
                )}
            </span>
        </span>
    );
}

/**
 * What a question about one mark names before it is answered: what the mark covers, with the whole
 * id, and the `facts` of its row. A composition the record does not list can be opened from here.
 */
export function MarkFacts({
    ehrId,
    covers,
    unnamed,
    facts,
}: Readonly<{
    ehrId: string;
    covers: MarkCovers;
    unnamed: string;
    facts: { id: string; label: string; value: string }[];
}>) {
    const t = useViewerMessages().legalMarks;
    const { day } = useRecorded();
    const marked =
        covers.kind === 'whole'
            ? [{ id: 'covers', label: t.covers, value: t.whole }]
            : [
                  { id: 'covers', label: t.composition, value: covers.name ?? unnamed },
                  ...(covers.start === null ? [] : [{ id: 'start', label: t.start, value: day(covers.start) }]),
                  {
                      id: 'object',
                      label: t.objectId,
                      value: <code className="font-mono text-xs break-all">{covers.voId}</code>,
                  },
              ];
    return (
        <>
            <DefinitionList items={[...marked, ...facts]} />
            {covers.kind === 'object' && covers.name === null ? (
                <p className="text-sm">
                    {t.openFirst}{' '}
                    <Link href={markedHref(ehrId, covers)} className="underline underline-offset-4">
                        {t.openComposition}
                    </Link>
                </p>
            ) : null}
        </>
    );
}
