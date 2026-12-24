// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    buttonVariants,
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
import { FileJsonIcon } from 'lucide-react';

import { Fact } from '@/components/Fact';
import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import type { ServerBuild } from '@/lib/server';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The base paths of the CDR's interfaces (`cdr::server::Bases`). */
type ServerBases = {
    openehr: string;
    extensions: string;
    management: string;
    openapi: string;
    openapiUrl: string | null;
};

/** The SMART discovery document's shown parts (`cdr::server::Discovery`). */
type SmartDiscovery = {
    issuer: string;
    grantTypes: string[];
    challengeMethods: string[];
    scopes: string[];
    capabilities: string[];
};

/** The page's props (`handlers::server::api`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    bases: ServerBases;
    build: Part<ServerBuild>;
    smart: Part<SmartDiscovery>;
};

/** A list of short codes, each as a badge. */
function Codes({ codes }: Readonly<{ codes: string[] }>) {
    return (
        <div className="flex flex-wrap gap-1">
            {codes.map((code) => (
                <Badge
                    key={code}
                    variant="outline"
                    className="h-auto max-w-full font-mono text-xs whitespace-normal [overflow-wrap:anywhere]"
                >
                    {code}
                </Badge>
            ))}
        </div>
    );
}

/**
 * The API and SMART page: the interfaces the CDR serves with the releases its build names and their
 * paths, a link to the OpenAPI document where a browser can open it, and the SMART discovery document clients sign in by.
 */
export default function Api({ off, bases, build, smart }: Readonly<Props>) {
    const t = useViewerMessages().serverApi;
    const spec = build.state === 'read' ? build.value.spec : null;
    const interfaces: [string, string | null, string][] = [
        [t.itsRest, spec?.itsRest ?? null, bases.openehr],
        [t.aql, spec?.aql ?? null, `${bases.openehr}/query`],
        [t.rm, spec?.rm ?? null, bases.openehr],
        [t.admin, t.ownExtension, `${bases.extensions}/admin`],
        [t.management, t.ownExtension, bases.management],
        [t.openapi, null, bases.openapi],
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        bases.openapiUrl ? (
                            <a
                                href={bases.openapiUrl}
                                target="_blank"
                                rel="noreferrer"
                                className={buttonVariants({ variant: 'outline' })}
                            >
                                <FileJsonIcon aria-hidden="true" />
                                {t.openapi}
                            </a>
                        ) : undefined
                    }
                />
                <ManagementOff endpoints={off} />
                <Card>
                    <CardHeader>
                        <CardTitle>{t.interfaces}</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-3">
                        {build.state === 'failed' && build.failure.kind !== 'off' ? (
                            <FailureNote failure={build.failure} />
                        ) : null}
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.interface}</TableHead>
                                    <TableHead>{t.version}</TableHead>
                                    <TableHead phone="under">{t.base}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {interfaces.map(([name, version, base]) => (
                                    <TableRow key={name}>
                                        <TableCell under={[{ label: t.base, value: <code>{base}</code> }]}>
                                            {name}
                                        </TableCell>
                                        <TableCell className="tabular-nums">{version ?? '–'}</TableCell>
                                        <TableCell phone="under">
                                            <code className="font-mono text-xs">{base}</code>
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.smart}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        {smart.state === 'failed' ? (
                            smart.failure.kind === 'off' ? (
                                <p className="text-muted-foreground text-sm">{t.smartOff}</p>
                            ) : (
                                <FailureNote failure={smart.failure} />
                            )
                        ) : (
                            <dl>
                                <Fact term={t.issuer}>
                                    <code className="font-mono text-xs">{smart.value.issuer}</code>
                                </Fact>
                                <Fact term={t.grants}>
                                    <Codes codes={smart.value.grantTypes} />
                                </Fact>
                                <Fact term={t.pkce}>
                                    {smart.value.challengeMethods.length > 0
                                        ? smart.value.challengeMethods.join(', ')
                                        : t.pkceNone}
                                </Fact>
                                <Fact term={t.scopes}>
                                    <Codes codes={smart.value.scopes} />
                                </Fact>
                                <Fact term={t.capabilities}>
                                    <Codes codes={smart.value.capabilities} />
                                </Fact>
                            </dl>
                        )}
                        <p className="text-muted-foreground mt-3 font-mono text-xs">{t.discovery}</p>
                    </CardContent>
                </Card>
            </div>
        </>
    );
}

Api.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverApi' }] });
