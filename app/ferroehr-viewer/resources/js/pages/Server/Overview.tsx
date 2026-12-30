// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
    type Tone,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';

import { Fact } from '@/components/Fact';
import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { stateTone, type Readiness, type ServerBuild } from '@/lib/server';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One production safeguard (`views::server::Safeguard`). */
type Safeguard = { token: string; standing: 'open' | 'accepted' | 'closed' };

/** The CDR's full status with its safeguards (`views::server::Standings`). */
type ServerStatus = {
    serverVersion: string;
    restApiVersion: string;
    timestamp: string;
    licence: { state: string; permittedUse: string | null; licensee: string | null; notAfter: string | null };
    deployment: { profile: string; gaps: string[]; accepted: string[] };
    support: { releaseDate: string | null; ends: string | null; status: string };
    safeguards: Safeguard[];
};

/** The page's props (`handlers::server::show`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    status: Part<ServerStatus>;
    readiness: Part<Readiness>;
    build: Part<ServerBuild>;
};

/** The tone of a safeguard's standing. */
const standingTone: Record<string, Tone> = { open: 'bad', accepted: 'warn', closed: 'ok' };

/** The production safeguards, each with its standing. */
function Safeguards({ status }: Readonly<{ status: ServerStatus }>) {
    const t = useViewerMessages().server;
    const open = status.safeguards.filter((row) => row.standing === 'open').length;
    return (
        <Card>
            <CardHeader className="flex flex-row items-center gap-2">
                <CardTitle>{t.safeguards}</CardTitle>
                {open > 0 ? <StatusBadge tone="bad">{t.open(open)}</StatusBadge> : null}
            </CardHeader>
            <CardContent>
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.safeguard}</TableHead>
                            <TableHead>{t.state}</TableHead>
                            <TableHead className="hidden sm:table-cell">{t.acceptedBy}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {status.safeguards.map((row) => (
                            <TableRow key={row.token}>
                                <TableCell className="whitespace-normal">{t.names[row.token] ?? row.token}</TableCell>
                                <TableCell>
                                    <StatusBadge tone={standingTone[row.standing] ?? 'neutral'}>
                                        {t.standings[row.standing] ?? row.standing}
                                    </StatusBadge>
                                </TableCell>
                                <TableCell className="text-muted-foreground hidden sm:table-cell">
                                    {row.standing === 'accepted' ? t.inConfiguration : null}
                                </TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            </CardContent>
        </Card>
    );
}

/** The CDR's profile, readiness and REST API. */
function Status({ status, readiness }: Readonly<Pick<Props, 'status' | 'readiness'>>) {
    const t = useViewerMessages().server;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.status}</CardTitle>
            </CardHeader>
            <CardContent>
                <dl>
                    <Fact term={t.readiness}>
                        {readiness.state === 'read' ? (
                            <span className="flex flex-wrap items-center gap-2">
                                <StatusBadge tone={stateTone[readiness.value.state]}>
                                    {t.readinessStates[readiness.value.state] ?? readiness.value.state}
                                </StatusBadge>
                                <span className="text-muted-foreground">{t.phases[readiness.value.phase]}</span>
                            </span>
                        ) : readiness.failure.kind === 'off' ? (
                            '–'
                        ) : (
                            <FailureNote failure={readiness.failure} />
                        )}
                    </Fact>
                    {status.state === 'read' ? (
                        <>
                            <Fact term={t.profile}>
                                <Badge variant="outline">
                                    {t.profiles[status.value.deployment.profile] ?? status.value.deployment.profile}
                                </Badge>
                            </Fact>
                            <Fact term={t.restApi}>ITS-REST {status.value.restApiVersion}</Fact>
                        </>
                    ) : null}
                </dl>
            </CardContent>
        </Card>
    );
}

/** Each dependency the readiness probe checked. */
function Components({ readiness }: Readonly<Pick<Props, 'readiness'>>) {
    const t = useViewerMessages().server;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.components}</CardTitle>
            </CardHeader>
            <CardContent>
                {readiness.state === 'failed' ? <FailureNote failure={readiness.failure} /> : null}
                {readiness.state === 'read' && readiness.value.indicators.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.noComponents}</p>
                ) : null}
                {readiness.state === 'read' ? (
                    <ul className="flex flex-col">
                        {readiness.value.indicators.map((indicator) => (
                            <li
                                key={indicator.name}
                                className="flex items-center justify-between gap-3 border-b py-2 text-sm last:border-b-0"
                            >
                                <span className="flex min-w-0 flex-col [overflow-wrap:anywhere]">
                                    <span>{indicator.name}</span>
                                    {indicator.detail ? (
                                        <span className="text-muted-foreground text-xs">{indicator.detail}</span>
                                    ) : null}
                                </span>
                                <StatusBadge className="shrink-0" tone={stateTone[indicator.state]}>
                                    {t.states[indicator.state] ?? indicator.state}
                                </StatusBadge>
                            </li>
                        ))}
                    </ul>
                ) : null}
            </CardContent>
        </Card>
    );
}

/** The build, the licence and the support period. */
function Build({ status, build }: Readonly<Pick<Props, 'status' | 'build'>>) {
    const t = useViewerMessages().server;
    const { date } = useFormat();
    const locale = useLocale();
    // The CDR names the last month of the support period, `2031-12`; anything else is drawn as it is.
    const month = (value: string) =>
        /^\d{4}-\d{2}$/.test(value)
            ? new Intl.DateTimeFormat(locale, { month: 'short', year: 'numeric', timeZone: 'UTC' }).format(
                  new Date(`${value}-01T00:00:00Z`),
              )
            : value;
    const licence = status.state === 'read' ? status.value.licence : null;
    const support = status.state === 'read' ? status.value.support : null;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.build}</CardTitle>
            </CardHeader>
            <CardContent>
                {build.state === 'failed' && build.failure.kind !== 'off' ? (
                    <FailureNote failure={build.failure} />
                ) : null}
                <dl>
                    {build.state === 'read' ? (
                        <>
                            <Fact term={t.version}>{build.value.version}</Fact>
                            <Fact term={t.commit}>
                                <code className="font-mono text-xs">{build.value.commit}</code>
                            </Fact>
                            <Fact term={t.built}>
                                {fill(t.builtWith, {
                                    date: /^\d{4}-\d{2}-\d{2}/.test(build.value.built)
                                        ? date(build.value.built)
                                        : build.value.built,
                                    rustc: build.value.rustc,
                                })}
                            </Fact>
                            <Fact term={t.specProfile}>
                                {fill(t.specs, {
                                    rm: build.value.spec.rm,
                                    rest: build.value.spec.itsRest,
                                    aql: build.value.spec.aql,
                                })}
                            </Fact>
                        </>
                    ) : null}
                    {licence ? (
                        <Fact term={t.licence}>
                            {licence.state === 'licensed'
                                ? fill(t.licensed, {
                                      use: licence.permittedUse ?? '',
                                      licensee: licence.licensee ?? '',
                                      date: licence.notAfter ? date(licence.notAfter) : '',
                                  })
                                : t.noLicence}
                        </Fact>
                    ) : null}
                    {support ? (
                        <Fact term={t.support}>
                            {fill(t.supports[support.status] ?? support.status, {
                                date: support.ends ? month(support.ends) : '',
                            })}
                        </Fact>
                    ) : null}
                </dl>
            </CardContent>
        </Card>
    );
}

/**
 * The Server overview: the production safeguards, the CDR's readiness and profile, each component
 * its readiness probe checks, and the build, licence and support period, from the CDR's management
 * surface. Each read stands alone. With the readiness endpoint off, the checks come without their detail.
 */
export default function Overview({ off, status, readiness, build }: Readonly<Props>) {
    const t = useViewerMessages().server;
    const { time } = useFormat();
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={
                        status.state === 'read' ? fill(t.line, { time: time(status.value.timestamp) }) : t.lineUnread
                    }
                />
                {status.state === 'read' ? <Safeguards status={status.value} /> : null}
                {status.state === 'failed' && status.failure.kind !== 'off' ? (
                    <FailureNote failure={status.failure} />
                ) : null}
                <div className="grid gap-6 lg:grid-cols-2">
                    <Status status={status} readiness={readiness} />
                    {readiness.state === 'failed' && readiness.failure.kind === 'off' ? null : (
                        <Components readiness={readiness} />
                    )}
                </div>
                {off.includes('info') && status.state === 'failed' ? null : <Build status={status} build={build} />}
                <ManagementOff endpoints={off} />
            </div>
        </>
    );
}

Overview.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverOverview' }] });
