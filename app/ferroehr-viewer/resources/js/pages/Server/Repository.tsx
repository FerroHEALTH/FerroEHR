// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Card, CardContent, CardDescription, CardHeader, CardTitle, PageHeader, useFormat } from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';

import { Fact } from '@/components/Fact';
import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The repository's identity (`cdr::server::Identity`). */
type RepositoryIdentity = { systemId: string | null; profile: string | null };

/** The page's props (`handlers::server::repository`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    identity: Part<RepositoryIdentity>;
    ehrs: Part<number>;
    compositions: Part<number>;
    parties: Part<number>;
    templates: Part<number>;
    storedQueries: Part<number>;
};

/** One count, or its refusal. */
function Count({ part }: Readonly<{ part: Part<number> }>) {
    const { number } = useFormat();
    return part.state === 'read' ? (
        <span className="tabular-nums">{number(part.value)}</span>
    ) : (
        <FailureNote failure={part.failure} />
    );
}

/** The repository's identity, or nothing where the CDR has the endpoint that names it switched off. */
function IdentityCard({ identity }: Readonly<{ identity: Part<RepositoryIdentity> }>) {
    const messages = useViewerMessages();
    const t = messages.server;
    const r = messages.serverRepository;
    if (identity.state === 'failed' && identity.failure.kind === 'off') {
        return null;
    }
    return (
        <Card>
            <CardHeader>
                <CardTitle>{r.identity}</CardTitle>
            </CardHeader>
            <CardContent>
                {identity.state === 'failed' ? (
                    <FailureNote failure={identity.failure} />
                ) : (
                    <dl>
                        <Fact term={r.systemId}>
                            {identity.value.systemId ? (
                                <code className="font-mono text-xs">{identity.value.systemId}</code>
                            ) : (
                                <span className="text-muted-foreground">{r.notSet}</span>
                            )}
                        </Fact>
                        {identity.value.systemId ? (
                            <Fact term={r.versionScheme}>
                                <code className="font-mono text-xs">{`uuid::${identity.value.systemId}::n`}</code>
                            </Fact>
                        ) : null}
                        {identity.value.profile ? (
                            <Fact term={r.profile}>{t.profiles[identity.value.profile] ?? identity.value.profile}</Fact>
                        ) : null}
                    </dl>
                )}
            </CardContent>
        </Card>
    );
}

/** What only a command on the CDR's own machine does with the whole repository. */
function Commands() {
    const r = useViewerMessages().serverRepository;
    const commands = [
        [r.dump, 'ferroehr dump'],
        [r.load, 'ferroehr load'],
        [r.compare, 'ferroehr integrity verify'],
    ] as const;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{r.byCommand}</CardTitle>
                <CardDescription>{r.byCommandLine}</CardDescription>
            </CardHeader>
            <CardContent>
                <dl>
                    {commands.map(([term, command]) => (
                        <Fact key={command} term={term}>
                            <code className="font-mono text-xs">{command}</code>
                        </Fact>
                    ))}
                </dl>
            </CardContent>
        </Card>
    );
}

/**
 * The repository: its identity as the CDR's configuration names it, and what it holds, each count its
 * own read of the CDR.
 */
export default function Repository(props: Readonly<Props>) {
    const r = useViewerMessages().serverRepository;
    const { identity, off } = props;
    const { administrator } = useReach();
    return (
        <>
            <Head title={r.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={r.title} description={r.line} />
                <ManagementOff endpoints={off} />
                <div className="grid gap-6 lg:grid-cols-2">
                    <IdentityCard identity={identity} />
                    <Card>
                        <CardHeader>
                            <CardTitle>{r.contents}</CardTitle>
                            <CardDescription>{r.contentsLine}</CardDescription>
                        </CardHeader>
                        <CardContent>
                            <dl>
                                <Fact term={r.ehrs}>
                                    <Count part={props.ehrs} />
                                </Fact>
                                <Fact term={r.compositions}>
                                    <Count part={props.compositions} />
                                </Fact>
                                <Fact term={r.parties}>
                                    <Count part={props.parties} />
                                </Fact>
                                <Fact term={r.templates}>
                                    <Count part={props.templates} />
                                </Fact>
                                <Fact term={r.storedQueries}>
                                    <Count part={props.storedQueries} />
                                </Fact>
                            </dl>
                        </CardContent>
                    </Card>
                </div>
                {administrator ? <Commands /> : null}
            </div>
        </>
    );
}

Repository.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverRepository' }] });
