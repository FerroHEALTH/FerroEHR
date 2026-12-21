// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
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
import { Head } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { VersionsCard } from '@/components/VersionsCard';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { AccessDirective, AccessSettings, Part, PatientRow, Revision, ScopeFacet } from '@/types/view';

/** The page's props (`handlers::access::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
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
    const system = useViewerMessages().ehrStatus.system;
    const { moment } = useFormat();
    const latest = revisions.state === 'read' ? revisions.value[0] : undefined;
    const scopes = (list: ScopeFacet[][], empty: string) =>
        list.length === 0
            ? empty
            : list
                  .map((facets) =>
                      facets
                          .map((facet) =>
                              facet.kind === 'party'
                                  ? (t.facets.party ?? '')
                                  : `${t.facets[facet.kind] ?? facet.kind}: ${facet.values.join(', ')}`,
                          )
                          .join(' · '),
                  )
                  .join('; ');
    const names = (directive: AccessDirective) =>
        [
            scopes(directive.names, t.everyone),
            directive.purposes.length > 0 ? fill(t.purposes, { purposes: directive.purposes.join(', ') }) : null,
        ]
            .filter((part): part is string => part !== null)
            .join(' · ');
    const period = (directive: AccessDirective) => {
        if (directive.from === null) return directive.until === null ? t.always : moment(directive.until);
        return directive.until === null
            ? fill(t.from, { from: moment(directive.from) })
            : fill(t.span, { from: moment(directive.from), until: moment(directive.until) });
    };
    const emergency = (directive: AccessDirective) => {
        if (directive.effect !== 'deny') return t.notApplicable;
        return directive.emergency ? t.overrides : t.holds;
    };
    const body = () => {
        if (settings.state === 'failed') return <FailureNote failure={settings.failure} />;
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
                                      committer: latest.commit.committer ?? system,
                                  })
                                : null,
                            fill(t.defaultLine, { default: t.defaults[shown.defaultAccess] ?? shown.defaultAccess }),
                        ]
                            .filter((part): part is string => part !== null)
                            .join(' · ')}
                    </CardDescription>
                </CardHeader>
                <CardContent className="overflow-x-auto">
                    {shown.directives.length === 0 ? (
                        <p className="text-muted-foreground text-sm">{t.none}</p>
                    ) : (
                        <Table>
                            <TableCaption className="sr-only">{t.caption}</TableCaption>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.directive}</TableHead>
                                    <TableHead>{t.kind}</TableHead>
                                    <TableHead>{t.effect}</TableHead>
                                    <TableHead>{t.covers}</TableHead>
                                    <TableHead>{t.names}</TableHead>
                                    <TableHead>{t.period}</TableHead>
                                    <TableHead>{t.emergency}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {shown.directives.map((directive, index) => (
                                    <TableRow key={`${index} ${directive.name}`}>
                                        <TableCell className="font-medium whitespace-normal">
                                            {directive.name}
                                        </TableCell>
                                        <TableCell>{t.kinds[directive.kind] ?? directive.kind}</TableCell>
                                        <TableCell>
                                            <Badge variant={directive.effect === 'deny' ? 'destructive' : 'outline'}>
                                                {t.effects[directive.effect] ?? directive.effect}
                                            </Badge>
                                        </TableCell>
                                        <TableCell className="whitespace-normal">
                                            {scopes(directive.covers, t.wholeRecord)}
                                        </TableCell>
                                        <TableCell className="whitespace-normal">{names(directive)}</TableCell>
                                        <TableCell className="whitespace-nowrap">{period(directive)}</TableCell>
                                        <TableCell>{emergency(directive)}</TableCell>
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
                <p className="text-muted-foreground text-sm">{t.line}</p>
                {body()}
                <VersionsCard revisions={revisions} system={system} />
            </div>
        </>
    );
}

RecordAccess.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'access' },
    ],
});
