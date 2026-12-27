// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    PageHeader,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import { FileTextIcon } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One section of the CDR's configuration (`views::settings::Section`). */
type SettingsSection = { name: string; entries: { key: string; value: string | null }[] };

/** The page's props (`handlers::settings::show`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    sections: Part<SettingsSection[]>;
};

/** The badge every value carries: it comes from the CDR's file. */
function FromFile() {
    const t = useViewerMessages().settings;
    return (
        <Badge variant="outline" className="gap-1">
            <FileTextIcon aria-hidden="true" className="size-3" />
            {t.fromFile}
        </Badge>
    );
}

/**
 * The Settings page: the configuration the CDR runs with, redacted, one card per section with each
 * setting's value and the From file badge, and the sections as links at the top.
 */
export default function Settings({ off, sections }: Readonly<Props>) {
    const t = useViewerMessages().settings;
    /** What stands where a setting has no value, or an empty one. */
    const absent = (value: string | null) => (value === null ? t.unset : t.empty);
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <ManagementOff endpoints={off} />
                {sections.state === 'failed' ? (
                    sections.failure.kind === 'off' ? null : (
                        <FailureNote failure={sections.failure} />
                    )
                ) : (
                    <>
                        <div className="flex flex-wrap items-center gap-2 text-sm">
                            <FromFile />
                            <span className="text-muted-foreground">{t.fromFileLine}</span>
                        </div>
                        <nav aria-label={t.sections} className="flex flex-wrap gap-2">
                            {sections.value.map((section) => (
                                <a
                                    key={section.name}
                                    href={`#settings-${section.name}`}
                                    className="text-muted-foreground hover:text-foreground rounded-md border px-2 py-1 font-mono text-xs"
                                >
                                    {section.name}
                                </a>
                            ))}
                        </nav>
                        {sections.value.map((section) => (
                            <Card key={section.name} id={`settings-${section.name}`} className="scroll-mt-20">
                                <CardHeader>
                                    <CardTitle className="font-mono">{`[${section.name}]`}</CardTitle>
                                </CardHeader>
                                <CardContent>
                                    <Table>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.key}</TableHead>
                                                <TableHead phone="under">{t.value}</TableHead>
                                                <TableHead>
                                                    <span className="sr-only">{t.fromFile}</span>
                                                </TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {section.entries.map((entry) => (
                                                <TableRow key={entry.key}>
                                                    <TableCell
                                                        under={[
                                                            {
                                                                label: t.value,
                                                                value: entry.value ? (
                                                                    <code>{entry.value}</code>
                                                                ) : (
                                                                    absent(entry.value)
                                                                ),
                                                            },
                                                        ]}
                                                    >
                                                        <code className="font-mono text-xs">{entry.key}</code>
                                                    </TableCell>
                                                    <TableCell phone="under" className="[overflow-wrap:anywhere]">
                                                        {entry.value ? (
                                                            <code className="font-mono text-xs">{entry.value}</code>
                                                        ) : (
                                                            <span className="text-muted-foreground">
                                                                {absent(entry.value)}
                                                            </span>
                                                        )}
                                                    </TableCell>
                                                    <TableCell className="text-right">
                                                        <FromFile />
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                </CardContent>
                            </Card>
                        ))}
                    </>
                )}
            </div>
        </>
    );
}

Settings.layout = (): FrameProps => ({ crumbs: [{ nav: 'settings' }] });
