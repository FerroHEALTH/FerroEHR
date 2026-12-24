// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { buttonVariants, ConfirmDialog, PageHeader, PageTabs, useFormat } from '@ferrohealth/ui';
import { Link, router, usePage } from '@inertiajs/react';
import { BlocksIcon, DownloadIcon, FileJsonIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { buildHref, templateHref } from '@/lib/template';
import { useReach } from '@/lib/reach';
import type { Part, TemplateRow } from '@/types/view';

/** What every tab of a template shows above it: its facts, its files, its deletion and the tabs. */
export function TemplateHeader({
    id,
    header,
    tab,
}: Readonly<{ id: string; header: Part<TemplateRow>; tab: 'tree' | 'web' | 'source' | 'compositions' }>) {
    const t = useViewerMessages().template;
    const { number, date } = useFormat();
    const { administrator } = useReach();
    const [deleting, setDeleting] = useState(false);
    const [processing, setProcessing] = useState(false);
    const { errors } = usePage().props;
    const remove = () =>
        router.delete(templateHref(id), {
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                setDeleting(false);
            },
        });
    const row = header.state === 'read' ? header.value : null;
    const line = row
        ? [
              row.concept,
              row.adl === '1.4' ? t.adl14 : t.adl2,
              row.archetypes === null ? null : fill(t.archetypes, { count: number(row.archetypes) }),
              row.compositions === null ? null : fill(t.compositions, { count: number(row.compositions) }),
              fill(t.uploaded, { date: date(row.uploaded) }),
          ]
              .filter((part) => part !== null)
              .join(' · ')
        : undefined;
    return (
        <>
            <RefusalAlert code={errors.cdr} explain={t.deleteStatus} />
            <PageHeader
                title={id}
                description={line}
                primary={
                    row?.adl === '1.4' ? (
                        <Link href={buildHref(id)} className={buttonVariants()}>
                            <BlocksIcon aria-hidden="true" />
                            {t.build}
                        </Link>
                    ) : undefined
                }
                secondary={
                    row ? (
                        <a
                            href={templateHref(id, 'download')}
                            download
                            className={buttonVariants({ variant: 'outline' })}
                        >
                            <DownloadIcon aria-hidden="true" />
                            {row.adl === '1.4' ? t.downloadOpt : t.downloadSource}
                        </a>
                    ) : undefined
                }
                more={
                    row
                        ? [
                              {
                                  id: 'example',
                                  label: t.example,
                                  icon: <FileJsonIcon aria-hidden="true" />,
                                  onSelect: () => window.location.assign(templateHref(id, 'example')),
                              },
                              ...(administrator
                                  ? [
                                        {
                                            id: 'delete',
                                            label: t.delete,
                                            destructive: true,
                                            onSelect: () => setDeleting(true),
                                        },
                                    ]
                                  : []),
                          ]
                        : undefined
                }
            />
            {header.state === 'failed' ? <FailureNote failure={header.failure} /> : null}
            <PageTabs
                label={t.views}
                tabs={[
                    { title: t.tree, href: templateHref(id), isActive: tab === 'tree' },
                    { title: t.web, href: templateHref(id, 'web'), isActive: tab === 'web' },
                    { title: t.source, href: templateHref(id, 'source'), isActive: tab === 'source' },
                    {
                        title: t.compositionsTab,
                        href: templateHref(id, 'compositions'),
                        isActive: tab === 'compositions',
                    },
                ]}
            />
            <ConfirmDialog
                open={deleting}
                onOpenChange={setDeleting}
                title={fill(t.deleteTitle, { id })}
                description={t.deleteLine}
                confirmLabel={t.deleteConfirm}
                onConfirm={remove}
                destructive
                typeToConfirm={id}
                typeToConfirmLabel={t.deleteType}
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.deleteRole}</p>
            </ConfirmDialog>
        </>
    );
}
