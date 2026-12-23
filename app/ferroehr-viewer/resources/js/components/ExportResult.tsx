// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button } from '@ferrohealth/ui';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { download, type Exported, type Format } from '@/lib/export';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/** Downloads every row of the run on screen, as CSV or as the CDR's own result set, or says why it cannot. */
export function ExportResult({ exported }: Readonly<{ exported: Exported }>) {
    const t = useViewerMessages();
    const [busy, setBusy] = useState(false);
    const [failure, setFailure] = useState<Failure | null>(null);
    const save = async (format: Format) => {
        setBusy(true);
        setFailure(await download(exported, format));
        setBusy(false);
    };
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
                        onClick={() => void save(format)}
                    >
                        <DownloadIcon aria-hidden="true" />
                        {t.query.exports[format]}
                    </Button>
                ))}
            </div>
            {failure ? (
                <p role="alert" className="text-destructive text-sm">
                    {[
                        t.failure[failure.kind],
                        failure.status === null ? null : fill(t.failure.status ?? '', { status: failure.status }),
                        failure.status === 400 ? t.query.exportTooLarge : null,
                    ]
                        .filter(Boolean)
                        .join(' ')}
                </p>
            ) : null}
        </div>
    );
}
