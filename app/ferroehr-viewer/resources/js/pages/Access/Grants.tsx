// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    DataTable,
    DataTableFacet,
    PageHeader,
    SegmentedChoice,
    StatusBadge,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { Codes } from '@/components/Codes';
import { FailureNote } from '@/components/FailureNote';
import { GiveGrant } from '@/components/GiveGrant';
import { useViewerMessages } from '@/lang';
import { standingTone, useValidity, written } from '@/lib/grants';
import { fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Failure, Listing, Part, Performer, Qualifier, Standing, Validity } from '@/types/view';

/** One system agent (`views::access::AgentRow`). */
type AgentRow = { id: string; name: string; clientId: string; issuer: string; actsFor: string[] };

/** One role that holds a grant (`views::access::RoleRow`). */
type GrantRoleRow = {
    id: string;
    name: string;
    performer: Performer;
    operations: string[];
    /** Each with the one operation it limits, or null when it limits every grant of the role. */
    qualifiers: (Qualifier & { operation: string | null })[];
    validity: Validity;
    standing: Standing;
};

/** The page's props (`handlers::access::grants`). */
type Props = {
    roles: Part<Listing<GrantRoleRow>>;
    agents: Part<Listing<AgentRow>>;
    linksCapped: boolean;
    unnamed: Failure | null;
};

/** Which list the page shows. */
type Shown = 'roles' | 'agents';

/** A condition of a role's grants, after the operation it limits when it does not limit them all. */
function limits(condition: Qualifier & { operation: string | null }): string {
    return condition.operation === null ? written(condition) : `${condition.operation}: ${written(condition)}`;
}

/** The text a filter compares a role by: its name, its performer and what it grants. */
function roleText(row: GrantRoleRow): string {
    return [row.name, row.performer.name ?? '', ...row.operations, ...row.qualifiers.map(limits)]
        .join(' ')
        .toLowerCase();
}

/** The text a filter compares an agent by. */
function agentText(row: AgentRow): string {
    return [row.name, row.clientId, row.issuer, ...row.actsFor].join(' ').toLowerCase();
}

/**
 * The roles that hold a grant of the access policy, with who performs each, what it grants and
 * whether it is in force; and the system agents with their client and the providers they act for.
 */
export default function Grants({ roles, agents, linksCapped, unnamed }: Readonly<Props>) {
    const t = useViewerMessages().grants;
    const { administrator } = useReach();
    const { number } = useFormat();
    const validity = useValidity();
    const [shown, setShown] = useState<Shown>('roles');
    const [giving, setGiving] = useState(false);
    const [filter, setFilter] = useState('');
    const [inForce, setInForce] = useState<string[]>([]);
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const term = filter.trim().toLowerCase();
    const allRoles = roles.state === 'read' ? roles.value.rows : [];
    const allAgents = agents.state === 'read' ? agents.value.rows : [];
    const roleRows = allRoles.filter(
        (row) => (term === '' || roleText(row).includes(term)) && (inForce.length === 0 || row.standing === 'inForce'),
    );
    const agentRows = allAgents.filter((row) => term === '' || agentText(row).includes(term));
    const slice = <T,>(rows: T[]) => rows.slice(page.index * page.size, (page.index + 1) * page.size);
    const search = {
        kind: 'live' as const,
        value: filter,
        onChange: (value: string) => {
            setFilter(value);
            setPage({ ...page, index: 0 });
        },
        placeholder: t.filter,
    };
    // A list that did not read has no count, and its tab says so while the other one shows.
    const tab = (name: string, listing: Part<Listing<unknown>>) =>
        listing.state === 'read' ? `${name} ${number(listing.value.rows.length)}` : `${name} (${t.notRead})`;
    const choice = (
        <SegmentedChoice
            label={t.show}
            name="shown"
            choices={[
                { value: 'roles', label: tab(t.roles, roles) },
                { value: 'agents', label: tab(t.agents, agents) },
            ]}
            value={shown}
            onChange={(value) => {
                setShown(value === 'agents' ? 'agents' : 'roles');
                setPage({ ...page, index: 0 });
            }}
        />
    );

    const roleColumns: DataTableColumn<GrantRoleRow>[] = [
        {
            id: 'role',
            header: t.role,
            cell: ({ row }) => (
                <Link
                    href={`/access-policy/grants/${row.original.id}`}
                    className="font-medium underline-offset-4 hover:underline"
                >
                    {row.original.name}
                </Link>
            ),
        },
        {
            id: 'performer',
            header: t.performedBy,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.performer.name ?? <span className="text-muted-foreground">{t.unnamed}</span>,
        },
        {
            id: 'grants',
            header: t.grants,
            cell: ({ row }) => (
                <span className="font-mono text-sm">
                    <Codes codes={row.original.operations} />
                </span>
            ),
        },
        {
            id: 'qualifier',
            header: t.qualifier,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.qualifiers.length > 0 ? (
                    <span className="text-muted-foreground font-mono text-sm">
                        <Codes codes={row.original.qualifiers.map(limits)} />
                    </span>
                ) : null,
        },
        {
            id: 'valid',
            header: t.valid,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => validity(row.original.validity),
        },
        {
            id: 'inForce',
            header: t.inForce,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => (
                <StatusBadge tone={standingTone[row.original.standing]}>
                    {t.standings[row.original.standing]}
                </StatusBadge>
            ),
        },
    ];

    const agentColumns: DataTableColumn<AgentRow>[] = [
        { id: 'agent', header: t.agent, cell: ({ row }) => <span className="font-medium">{row.original.name}</span> },
        {
            id: 'client',
            header: t.clientId,
            meta: { phone: 'under' },
            cell: ({ row }) => <span className="font-mono text-sm">{row.original.clientId}</span>,
        },
        {
            id: 'issuer',
            header: t.issuer,
            meta: { phone: 'under' },
            cell: ({ row }) => <span className="text-muted-foreground font-mono text-sm">{row.original.issuer}</span>,
        },
        { id: 'actsFor', header: t.actsFor, cell: ({ row }) => row.original.actsFor.join(', ') },
    ];

    const capped = (listing: Part<Listing<unknown>>) =>
        listing.state === 'read' && listing.value.capped ? (
            <p className="text-muted-foreground text-sm">{fill(t.capped, { count: number(500) })}</p>
        ) : null;

    return (
        <>
            <Head title={t.grantsTitle} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.grantsTitle}
                    description={t.grantsLine}
                    primary={
                        administrator && allRoles.length > 0 ? (
                            <Button onClick={() => setGiving(true)}>{t.give}</Button>
                        ) : undefined
                    }
                />
                <GiveGrant
                    roles={allRoles.map((row) => ({ id: row.id, name: row.name }))}
                    open={giving}
                    onOpenChange={setGiving}
                />
                {unnamed ? (
                    <p className="text-muted-foreground text-sm" role="status">
                        {fill(t.namesFailed, { status: unnamed.status ?? '' })}
                    </p>
                ) : null}
                {shown === 'roles' ? (
                    <DataTable
                        caption={t.rolesCaption}
                        columns={roleColumns}
                        rows={slice(roleRows)}
                        rowId={(row) => row.id}
                        page={{ index: page.index, size: page.size, total: roleRows.length }}
                        sorting={[]}
                        search={search}
                        filters={
                            <>
                                {choice}
                                <DataTableFacet
                                    title={t.inForce}
                                    options={[
                                        {
                                            value: 'inForce',
                                            label: t.inForceOnly,
                                            count: allRoles.filter((row) => row.standing === 'inForce').length,
                                        },
                                    ]}
                                    selected={inForce}
                                    onChange={(selected) => {
                                        setInForce(selected);
                                        setPage({ ...page, index: 0 });
                                    }}
                                    clearLabel={t.clear}
                                />
                            </>
                        }
                        onSortingChange={() => undefined}
                        onPageChange={setPage}
                        empty={
                            roles.state === 'read' ? (
                                <p className="text-muted-foreground text-sm">
                                    {allRoles.length === 0 ? t.noRoles : t.noMatch}
                                </p>
                            ) : (
                                <FailureNote failure={roles.failure} />
                            )
                        }
                    />
                ) : (
                    <DataTable
                        caption={t.agentsCaption}
                        columns={agentColumns}
                        rows={slice(agentRows)}
                        rowId={(row) => row.id}
                        page={{ index: page.index, size: page.size, total: agentRows.length }}
                        sorting={[]}
                        search={search}
                        filters={choice}
                        onSortingChange={() => undefined}
                        onPageChange={setPage}
                        empty={
                            agents.state === 'read' ? (
                                <p className="text-muted-foreground text-sm">
                                    {allAgents.length === 0 ? t.noAgents : t.noMatch}
                                </p>
                            ) : (
                                <FailureNote failure={agents.failure} />
                            )
                        }
                    />
                )}
                {capped(shown === 'roles' ? roles : agents)}
                {shown === 'agents' && linksCapped ? (
                    <p className="text-muted-foreground text-sm">{fill(t.linksCapped, { count: number(500) })}</p>
                ) : null}
            </div>
        </>
    );
}

Grants.layout = (): FrameProps => ({ crumbs: [{ nav: 'accessPolicy' }, { nav: 'grants' }] });
