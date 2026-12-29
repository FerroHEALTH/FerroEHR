// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';
import { TriangleAlertIcon } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { compositionHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { Branch, Lacking, Part } from '@/types/view';

/** Says that a change made here may be missing from what the page shows, and opens each; nothing without one. */
export function LeftOutNote({
    ehrId,
    rows,
    more = false,
}: Readonly<{
    ehrId: string;
    /** Each composition with its changes; `name` stays away on the page of the composition itself. */
    rows: { name?: string | null; branches: Branch[] }[];
    /** Whether the record can hold more of them. */
    more?: boolean;
}>) {
    const messages = useViewerMessages();
    const t = messages.record;
    const links = rows.flatMap(({ name, branches }) =>
        branches.map(({ uid, tree }) => ({
            uid,
            text:
                name === undefined
                    ? fill(t.openBranch, { tree })
                    : fill(t.openBranchOf, { name: name ?? messages.composition.unnamed, tree }),
        })),
    );
    if (links.length === 0) return null;
    return (
        <Alert>
            <TriangleAlertIcon aria-hidden="true" />
            <AlertTitle>{t.leftOut}</AlertTitle>
            <AlertDescription className="flex flex-wrap gap-x-4 gap-y-1">
                {links.map(({ uid, text }) => (
                    <Link key={uid} href={compositionHref(ehrId, uid)} className="underline underline-offset-4">
                        {text}
                    </Link>
                ))}
                {more ? <span>{t.leftOutMore}</span> : null}
            </AlertDescription>
        </Alert>
    );
}

/** The note above a list of the record `ehrId`, or how its read failed. */
export function ListLacks({ ehrId, leftOut }: Readonly<{ ehrId: string; leftOut: Part<Lacking> }>) {
    return leftOut.state === 'failed' ? (
        <FailureNote failure={leftOut.failure} />
    ) : (
        <LeftOutNote ehrId={ehrId} rows={leftOut.value.rows} more={leftOut.value.more} />
    );
}
