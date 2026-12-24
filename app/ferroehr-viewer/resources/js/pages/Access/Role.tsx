// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DefinitionList,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { ChevronLeftIcon } from 'lucide-react';
import { useState } from 'react';

import { Codes } from '@/components/Codes';
import { FailureNote } from '@/components/FailureNote';
import { GiveGrant } from '@/components/GiveGrant';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { standingTone, useValidity, written } from '@/lib/grants';
import type { FrameProps } from '@/types/global';
import type { Commit, Failure, GrantView, Part, Performer, Standing, Validity } from '@/types/view';

/** One role with its grants, its performer and its versions (`views::access::RoleDetail`). */
type RoleDetail = {
    id: string;
    name: string;
    grants: GrantView[];
    performer: Performer;
    validity: Validity;
    standing: Standing;
    history: Part<{ versions: number; created: Commit; changed: Commit }>;
};

/** The page's props (`handlers::access::role`). */
type Props = { role: Part<RoleDetail>; unnamed: Failure | null };

/** The address of the list the role belongs to. */
const GRANTS = '/access-policy/grants';

/**
 * One role of the access policy: what it permits under which condition, who performs it, and the
 * policy party's id, version and commits.
 */
export default function Role({ role, unnamed }: Readonly<Props>) {
    const messages = useViewerMessages();
    const t = messages.role;
    const g = messages.grants;
    const kinds = messages.parties.kinds;
    const { moment } = useFormat();
    const validity = useValidity();
    const commit = (made: Commit) =>
        made.committer ? fill(t.by, { at: moment(made.committed), who: made.committer }) : moment(made.committed);
    const detail = role.state === 'read' ? role.value : null;
    const [giving, setGiving] = useState(false);
    return (
        <>
            <Head title={detail?.name ?? g.grantsTitle} />
            <div className="flex flex-col gap-6">
                <Link
                    href={GRANTS}
                    className="text-muted-foreground hover:text-foreground inline-flex w-fit items-center gap-1 text-sm"
                >
                    <ChevronLeftIcon className="size-4" aria-hidden="true" />
                    {t.back}
                </Link>
                {detail ? (
                    <>
                        <PageHeader
                            title={detail.name}
                            description={t.roleLine}
                            primary={<Button onClick={() => setGiving(true)}>{g.giveRole}</Button>}
                        />
                        <GiveGrant
                            roles={[{ id: detail.id, name: detail.name }]}
                            role={detail.id}
                            open={giving}
                            onOpenChange={setGiving}
                        />
                        <div className="grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
                            <div className="flex min-w-0 flex-col gap-6">
                                <section className="flex flex-col gap-3">
                                    <h2 className="text-base font-semibold">{t.permissions}</h2>
                                    <Card className="overflow-clip py-0">
                                        <Table>
                                            <TableHeader>
                                                <TableRow>
                                                    <TableHead scope="col">{t.permission}</TableHead>
                                                    <TableHead scope="col">{t.condition}</TableHead>
                                                    <TableHead scope="col">{g.valid}</TableHead>
                                                    <TableHead scope="col">{g.inForce}</TableHead>
                                                </TableRow>
                                            </TableHeader>
                                            <TableBody>
                                                {detail.grants.map((grant, index) => (
                                                    <TableRow key={`${grant.operation}-${index}`}>
                                                        <TableCell className="font-mono text-sm">
                                                            <Codes codes={[grant.operation]} />
                                                        </TableCell>
                                                        <TableCell className="font-mono text-sm">
                                                            {grant.qualifiers.length === 0 ? (
                                                                <span className="text-muted-foreground font-sans">
                                                                    {t.noCondition}
                                                                </span>
                                                            ) : (
                                                                <Codes codes={grant.qualifiers.map(written)} />
                                                            )}
                                                        </TableCell>
                                                        <TableCell oneLine>{validity(grant.validity)}</TableCell>
                                                        <TableCell oneLine>
                                                            <StatusBadge tone={standingTone[grant.standing]}>
                                                                {g.standings[grant.standing]}
                                                            </StatusBadge>
                                                        </TableCell>
                                                    </TableRow>
                                                ))}
                                            </TableBody>
                                        </Table>
                                    </Card>
                                </section>
                                <section className="flex flex-col gap-3">
                                    <h2 className="text-base font-semibold">{t.performer}</h2>
                                    <Card className="overflow-clip py-0">
                                        <Table>
                                            <TableHeader>
                                                <TableRow>
                                                    <TableHead scope="col">{t.holder}</TableHead>
                                                    <TableHead scope="col">{t.kind}</TableHead>
                                                    <TableHead scope="col">{t.since}</TableHead>
                                                </TableRow>
                                            </TableHeader>
                                            <TableBody>
                                                <TableRow>
                                                    <TableCell className="font-medium">
                                                        {detail.performer.name ?? (
                                                            <span className="text-muted-foreground">
                                                                {unnamed
                                                                    ? fill(g.namesFailed, {
                                                                          status: unnamed.status ?? '',
                                                                      })
                                                                    : g.unnamed}
                                                            </span>
                                                        )}
                                                    </TableCell>
                                                    <TableCell oneLine>
                                                        {detail.performer.kind ? kinds[detail.performer.kind] : ''}
                                                    </TableCell>
                                                    <TableCell oneLine>{validity(detail.validity)}</TableCell>
                                                </TableRow>
                                            </TableBody>
                                        </Table>
                                    </Card>
                                </section>
                            </div>
                            <Card>
                                <CardHeader>
                                    <CardTitle>{t.policyParty}</CardTitle>
                                </CardHeader>
                                <CardContent className="flex flex-col gap-4">
                                    <DefinitionList
                                        items={[
                                            {
                                                id: 'id',
                                                label: t.partyId,
                                                value: <span className="font-mono break-all">{detail.id}</span>,
                                            },
                                            {
                                                id: 'inForce',
                                                label: g.inForce,
                                                value: g.standings[detail.standing],
                                            },
                                            ...(detail.history.state === 'read'
                                                ? [
                                                      {
                                                          id: 'version',
                                                          label: t.policyVersion,
                                                          value: detail.history.value.versions,
                                                      },
                                                      {
                                                          id: 'created',
                                                          label: t.created,
                                                          value: commit(detail.history.value.created),
                                                      },
                                                      {
                                                          id: 'changed',
                                                          label: t.lastChanged,
                                                          value: commit(detail.history.value.changed),
                                                      },
                                                  ]
                                                : []),
                                        ]}
                                    />
                                    {detail.history.state === 'failed' ? (
                                        <FailureNote failure={detail.history.failure} />
                                    ) : null}
                                </CardContent>
                            </Card>
                        </div>
                    </>
                ) : role.state === 'failed' ? (
                    <FailureNote failure={role.failure} />
                ) : null}
            </div>
        </>
    );
}

Role.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'accessPolicy' },
        { nav: 'grants', href: GRANTS },
        ...(props.role.state === 'read' ? [{ title: props.role.value.name }] : []),
    ],
});
