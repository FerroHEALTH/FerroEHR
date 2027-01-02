// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button, useFormat } from '@ferrohealth/ui';
import { useState } from 'react';

import { AboutNote } from '@/components/AboutNote';
import { ComposedTime } from '@/components/ComposedTime';
import { DraftNote } from '@/components/DraftNote';
import { useFiledUnder } from '@/components/FiledUnder';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Statement } from '@/types/view';

/** The most statements a list shows before it is opened. */
const SHOWN = 5;

/**
 * Statements of a record in the words of their authors, newest first, each with its date. The page
 * puts no phrase of its own in their place: what an author excluded can be less than it seems.
 */
export function StatedList({ rows, label }: Readonly<{ rows: Statement[]; label: string }>) {
    const t = useViewerMessages().summary;
    const { number } = useFormat();
    const filedUnder = useFiledUnder();
    const [open, setOpen] = useState(false);
    return (
        <>
            <ul aria-label={label} className="flex flex-col gap-3">
                {(open ? rows : rows.slice(0, SHOWN)).map((row, index) => {
                    const details = [...row.details, filedUnder(row.sections)].filter((words) => words !== null);
                    return (
                        <li key={index} className="flex min-w-0 flex-col">
                            {row.words === null ? (
                                <span className="text-sm font-medium">{t.wordless}</span>
                            ) : (
                                <q className="text-sm font-medium break-words">{row.words}</q>
                            )}
                            <DraftNote draft={row.draft} />
                            <AboutNote about={row.about} />
                            {details.length > 0 ? (
                                <span className="text-muted-foreground text-sm break-words">{details.join(' · ')}</span>
                            ) : null}
                            <span className="text-muted-foreground text-sm">
                                <ComposedTime start={row.start} committed={row.committed} />
                            </span>
                        </li>
                    );
                })}
            </ul>
            {rows.length > SHOWN ? (
                <Button
                    variant="outline"
                    size="sm"
                    className="self-start"
                    aria-expanded={open}
                    onClick={() => setOpen(!open)}
                >
                    {open ? t.fewerStated : fill(t.allStated, { count: number(rows.length) })}
                </Button>
            ) : null}
        </>
    );
}
