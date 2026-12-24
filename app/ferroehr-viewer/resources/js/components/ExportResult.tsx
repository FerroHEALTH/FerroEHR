// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button } from '@ferrohealth/ui';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { download, type Exported } from '@/lib/export';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/** One download at a time, with the failure of the last. */
export function useDownload() {
    const [busy, setBusy] = useState(false);
    const [failure, setFailure] = useState<Failure | null>(null);
    const save = (exported: Exported) => {
        setBusy(true);
        void download(exported).then((answered) => {
            setFailure(answered);
            setBusy(false);
        });
    };
    return { busy, failure, save };
}

/** Why there is no file, with the CDR's status and `hint`, what the user can do about it. */
export function ExportFailure({ failure, hint }: Readonly<{ failure: Failure | null; hint?: string }>) {
    const t = useViewerMessages().failure;
    if (!failure) return null;
    return (
        <p role="alert" className="text-destructive text-sm">
            {[
                t[failure.kind],
                failure.status === null ? null : `${fill(t.status ?? '', { status: failure.status })}.`,
                hint,
            ]
                .filter(Boolean)
                .join(' ')}
        </p>
    );
}

/** Downloads every row of the run on screen, as CSV or as the CDR's own result set, or says why it cannot. */
export function ExportResult({ exported }: Readonly<{ exported: Exported }>) {
    const t = useViewerMessages();
    const { busy, failure, save } = useDownload();
    return (
        <div className="flex flex-col gap-2">
            <div className="flex flex-wrap gap-2">
                {(['csv', 'json'] as const).map((format) => (
                    <Button
                        key={format}
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={() => save({ ...exported, run: { ...exported.run, format } })}
                    >
                        <DownloadIcon aria-hidden="true" />
                        {t.query.exports[format]}
                    </Button>
                ))}
            </div>
            <ExportFailure failure={failure} hint={failure?.status === 400 ? t.query.exportTooLarge : undefined} />
        </div>
    );
}
