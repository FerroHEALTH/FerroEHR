// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat, useLocale } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';

import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { compositionHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import type { Draft, Part } from '@/types/view';

/** A draft that stands over a finished version (`views::record::Unfinished`). */
export type Unfinished = {
    composition: string;
    name: string | null;
    draft: Draft;
    finished: string;
    number: number | null;
};

/**
 * The drafts that took the place of a finished version in every list of the record, each with a link to
 * the draft and one to that version; nothing for a record without one.
 */
export function OverFinished({
    ehrId,
    drafts,
    more,
}: Readonly<{ ehrId: string; drafts: Part<Unfinished[]>; more: boolean }>) {
    const t = useViewerMessages().summary;
    const { number } = useFormat();
    const locale = useLocale();
    if (drafts.state === 'failed') return <FailureNote failure={drafts.failure} />;
    const count = drafts.value.length;
    if (count === 0) return more ? <p role="note">{t.moreDrafts}</p> : null;
    return (
        <Alert>
            <AlertTitle>{counted(locale, count, t.overFinished, number(count))}</AlertTitle>
            <AlertDescription>
                <ul className="flex flex-col gap-2">
                    {drafts.value.map((row) => (
                        <li key={row.composition} className="flex flex-wrap items-center gap-x-3 gap-y-1">
                            <Link
                                href={compositionHref(ehrId, row.composition)}
                                className="text-foreground font-medium"
                            >
                                {row.name ?? t.unnamed}
                            </Link>
                            <DraftNote draft={row.draft} />
                            <Link href={compositionHref(ehrId, row.finished)}>
                                {row.number === null
                                    ? t.finishedVersion
                                    : fill(t.finishedNumber, { number: number(row.number) })}
                            </Link>
                        </li>
                    ))}
                </ul>
                {more ? <p>{t.moreDrafts}</p> : null}
            </AlertDescription>
        </Alert>
    );
}
