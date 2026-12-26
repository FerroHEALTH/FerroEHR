// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    buttonVariants,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';

import { ControllerSettings } from '@/components/ControllerSettings';
import { DirectiveLines, UndrawnSettings } from '@/components/DirectiveLines';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { VersionsCard } from '@/components/VersionsCard';
import { useViewerMessages } from '@/lang';
import { useCommitter } from '@/lib/committer';
import { useDirectiveWords } from '@/lib/access';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { AccessDirective, AccessSettings, Part, PatientRow, Revision } from '@/types/view';

/** The page's props (`handlers::access::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    settings: Part<AccessSettings>;
    revisions: Part<Revision[]>;
    now: string;
};

/**
 * A record's access settings: the directives of its `EHR_ACCESS`, each with what it covers, whom it
 * names, its period and whether an emergency overrides it, and the versions of the settings.
 */
export default function RecordAccess({ ehrId, record, settings, revisions, now }: Readonly<Props>) {
    const t = useViewerMessages().access;
    const committerOf = useCommitter();
    const { moment } = useFormat();
    const latest = revisions.state === 'read' ? revisions.value[0] : undefined;
    const words = useDirectiveWords();
    const emergency = (directive: AccessDirective) => {
        if (directive.effect !== 'deny') return t.notApplicable;
        return directive.emergency ? t.overrides : t.holds;
    };
    const body = () => {
        if (settings.state === 'failed')
            return <FailureNote failure={settings.failure} explain={{ 403: t.closed, 404: t.closed }} />;
        const shown = settings.value;
        if (shown.kind === 'other') {
            return (
                <p className="text-muted-foreground text-sm">
                    {shown.scheme === null ? t.noSettings : fill(t.otherScheme, { scheme: shown.scheme })}
                </p>
            );
        }
        return (
            <Card className="min-w-0">
                <CardHeader>
                    <CardTitle>{t.directives}</CardTitle>
                    <CardDescription>
                        {[
                            latest?.commit
                                ? fill(t.versionLine, {
                                      number: latest.number ?? shown.number ?? '',
                                      date: moment(latest.commit.committed),
                                      committer: committerOf(latest.commit),
                                  })
                                : null,
                            fill(t.defaultLine, { default: t.defaults[shown.defaultAccess] ?? shown.defaultAccess }),
                        ]
                            .filter((part): part is string => part !== null)
                            .join(' · ')}
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    {shown.directives.length === 0 ? (
                        <p className="text-muted-foreground text-sm">{t.none}</p>
                    ) : (
                        <Table>
                            <TableCaption className="sr-only">{t.caption}</TableCaption>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.directive}</TableHead>
                                    <TableHead phone="under">{t.kind}</TableHead>
                                    <TableHead>{t.effect}</TableHead>
                                    <TableHead phone="under">{t.rule}</TableHead>
                                    <TableHead phone="under">{t.emergency}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {shown.directives.map((directive, index) => (
                                    <TableRow key={`${index} ${directive.name}`}>
                                        <TableCell
                                            className="font-medium"
                                            under={[
                                                { label: t.kind, value: words.kind(directive.kind) },
                                                { label: t.rule, value: <DirectiveLines directive={directive} /> },
                                                { label: t.emergency, value: emergency(directive) },
                                            ]}
                                        >
                                            {directive.name}
                                        </TableCell>
                                        <TableCell phone="under" oneLine>
                                            {words.kind(directive.kind)}
                                        </TableCell>
                                        <TableCell oneLine>
                                            <Badge variant={directive.effect === 'deny' ? 'destructive' : 'outline'}>
                                                {words.effect(directive.effect)}
                                            </Badge>
                                        </TableCell>
                                        <TableCell phone="under">
                                            <DirectiveLines directive={directive} />
                                        </TableCell>
                                        <TableCell phone="under" oneLine>
                                            {emergency(directive)}
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    )}
                </CardContent>
            </Card>
        );
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="access" now={now} />
                <div className="flex flex-wrap items-start justify-between gap-3">
                    <p className="text-muted-foreground max-w-prose text-sm">{t.line}</p>
                    {settings.state === 'read' && settings.value.kind === 'directives' ? (
                        <Link href={recordHref(ehrId, 'access/edit')} className={buttonVariants()}>
                            {t.edit}
                        </Link>
                    ) : null}
                </div>
                {body()}
                {settings.state === 'read' && settings.value.kind === 'directives' ? (
                    <>
                        <ControllerSettings marking={settings.value.marking} exclusions={settings.value.exclusions} />
                        <UndrawnSettings members={settings.value.undrawn} />
                    </>
                ) : null}
                <VersionsCard revisions={revisions} />
            </div>
        </>
    );
}

RecordAccess.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'access' },
    ],
});
