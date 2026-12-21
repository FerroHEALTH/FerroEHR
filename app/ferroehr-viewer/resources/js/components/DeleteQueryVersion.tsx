// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ConfirmDialog } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { storedHref } from '@/lib/stored';

/**
 * The confirmation before one version of a stored query is deleted: what callers of it get, which
 * version stays, and the version typed before the button acts. `children` may pick the version.
 */
export function DeleteQueryVersion({
    qualified,
    version,
    kept,
    open,
    onOpenChange,
    children,
}: Readonly<{
    qualified: string;
    version: string;
    /** The version that stays, when one does and the page knows it. */
    kept: string | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    children?: ReactNode;
}>) {
    const t = useViewerMessages().stored;
    const [processing, setProcessing] = useState(false);
    const remove = () =>
        router.delete(`${storedHref(qualified, 'versions')}/${version}`, {
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                onOpenChange(false);
            },
        });
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={fill(t.deleteTitle, { qualified, version })}
            description={kept === null ? t.deleteLine : `${fill(t.deleteKept, { version: kept })} ${t.deleteLine}`}
            confirmLabel={t.deleteConfirm}
            onConfirm={remove}
            destructive
            typeToConfirm={version}
            typeToConfirmLabel={t.deleteType}
            processing={processing}
        >
            {children}
        </ConfirmDialog>
    );
}
