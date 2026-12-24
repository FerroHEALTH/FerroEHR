// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, Button, useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { RecordHead } from '@/types/view';

/**
 * Says that the record is archived, on every page of it: its lists are AQL, which leaves archived
 * content out, so a list looks empty, or complete when a later write brought part of it back.
 */
export function ArchivedNote({
    since,
    onRestore,
}: Readonly<{
    since: string;
    /** Opens the restore, for a user who may ask for it. */
    onRestore?: () => void;
}>) {
    const t = useViewerMessages().record;
    const { moment } = useFormat();
    return (
        <Alert variant="destructive">
            <AlertTitle>{fill(t.archived, { since: moment(since) })}</AlertTitle>
            <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
                <span>{onRestore ? t.archivedLine : `${t.archivedLine} ${t.archivedAsk}`}</span>
                {onRestore ? (
                    <Button type="button" variant="outline" size="sm" onClick={onRestore}>
                        {t.restore}
                    </Button>
                ) : null}
            </AlertDescription>
        </Alert>
    );
}

/** What an empty list of `record` says: `none`, or that an archived record's content is not shown. */
export function EmptyList({ record, none }: Readonly<{ record: RecordHead; none: string }>) {
    const t = useViewerMessages().record;
    return <p className="text-muted-foreground text-sm">{record.archivedAt === null ? none : t.archivedEmpty}</p>;
}
