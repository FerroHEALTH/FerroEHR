// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { HelpPage, StatusBadge, useRecentRequests, type AboutSection } from '@ferrohealth/ui';
import { Head, usePage } from '@inertiajs/react';
import { LayoutGridIcon, ShieldCheckIcon, TerminalIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { everyShortcut } from '@/lib/shortcuts';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The book every guide links into. */
const BOOK = 'https://ferroehr.eu/docs/latest/';

/** The release notes as plain text: a Markdown link keeps its text, so no address runs past the card. */
function plainNotes(notes: string): string {
    return notes.replaceAll(/\[([^\]]+)\]\([^)]+\)/g, '$1');
}

/** This build of the viewer (`about::About`). */
type Build = { commit: string; built: string; notes: string; components: { name: string; version: string }[] };

/** The CDR as About states it (`handlers::help::Server`). */
type Server = { version: string; restApi: string };

/** The manufacturer, as the running system names it (`manufacturer::Manufacturer`). */
type Manufacturer = { name: string; postal_address: string; email: string; website: string };

/** The book, what is new, the diagnostic and About, read from this build and from the CDR. */
export default function Help({
    build,
    server,
    manufacturer,
}: Readonly<{ build: Build; server: Part<Server>; manufacturer: Manufacturer }>) {
    const t = useViewerMessages();
    const h = t.help;
    const { product, site, requestId } = usePage().props;
    const requestIds = useRecentRequests(requestId ?? null);
    const cdrLine =
        server.state === 'read'
            ? fill(h.cdrVersion, { version: server.value.version, rest: server.value.restApi })
            : h.unreachable;
    const diagnostic = [
        `FerroEHR Viewer ${product.version}${build.commit ? ` (${build.commit.slice(0, 10)})` : ''}`,
        `${h.cdr}: ${cdrLine}`,
        `${h.manufacturer}: ${manufacturer.name}, ${manufacturer.postal_address}, ${manufacturer.email}`,
    ].join('\n');
    const sections: AboutSection[] = [
        {
            id: 'viewer',
            title: h.viewer,
            facts: [
                { id: 'version', label: h.version, value: product.version },
                {
                    id: 'commit',
                    label: h.commit,
                    value: build.commit ? <code>{build.commit.slice(0, 10)}</code> : h.unnamed,
                },
                { id: 'built', label: h.built, value: build.built || h.unnamed },
                { id: 'licence', label: h.licence, value: 'Business Source License 1.1' },
                { id: 'organisation', label: h.organisation, value: site.organisation || '–' },
                { id: 'specifications', label: h.specifications, value: h.specificationList },
            ],
        },
        {
            id: 'manufacturer',
            title: h.manufacturer,
            facts: [
                { id: 'name', label: h.name, value: manufacturer.name },
                { id: 'address', label: h.address, value: manufacturer.postal_address },
                {
                    id: 'contact',
                    label: h.contact,
                    value: <a href={`mailto:${manufacturer.email}`}>{manufacturer.email}</a>,
                },
                {
                    id: 'website',
                    label: h.website,
                    value: <a href={manufacturer.website}>{manufacturer.website}</a>,
                },
            ],
        },
        {
            id: 'cdr',
            title: h.cdr,
            facts: [
                { id: 'cdr', label: h.version, value: cdrLine },
                {
                    id: 'state',
                    label: h.state,
                    value: (
                        <StatusBadge tone={server.state === 'read' ? 'ok' : 'bad'}>
                            {server.state === 'read' ? t.status.up : t.status.down}
                        </StatusBadge>
                    ),
                },
            ],
        },
        {
            id: 'components',
            title: h.components,
            facts: build.components.map((component) => ({
                id: component.name,
                label: component.name,
                value: <code>{component.version}</code>,
            })),
        },
    ];
    return (
        <>
            <Head title={h.about} />
            <HelpPage
                docsSearch={{ action: BOOK, param: 'search' }}
                tasks={[
                    {
                        id: 'dashboard',
                        title: h.tasks.dashboard.title,
                        description: h.tasks.dashboard.description,
                        href: `${BOOK}viewer/index.html`,
                        icon: <LayoutGridIcon aria-hidden="true" />,
                    },
                    {
                        id: 'access',
                        title: h.tasks.access.title,
                        description: h.tasks.access.description,
                        href: `${BOOK}access-log.html`,
                        icon: <ShieldCheckIcon aria-hidden="true" />,
                    },
                    {
                        id: 'query',
                        title: h.tasks.query.title,
                        description: h.tasks.query.description,
                        href: `${BOOK}querying-aql.html`,
                        icon: <TerminalIcon aria-hidden="true" />,
                    },
                ]}
                guides={[
                    { id: 'book', title: h.guides.book, href: BOOK },
                    { id: 'viewer', title: h.guides.viewer, href: `${BOOK}viewer/index.html` },
                    { id: 'administration', title: h.guides.administration, href: `${BOOK}operations.html` },
                    { id: 'api', title: h.guides.api, href: `${BOOK}using-the-api/index.html` },
                    { id: 'aql', title: h.guides.aql, href: `${BOOK}querying-aql.html` },
                ]}
                shortcuts={everyShortcut(t.shortcuts)}
                release={{
                    version: product.version,
                    notes: [plainNotes(build.notes) || h.noNotes],
                    allHref: 'https://github.com/FerroHEALTH/FerroEHR/blob/main/CHANGELOG.md',
                }}
                diagnostic={{
                    text: diagnostic,
                    requestIds,
                    supportHref: 'https://github.com/FerroHEALTH/FerroEHR/issues/new/choose',
                }}
                about={{ sections, text: diagnostic }}
            />
        </>
    );
}

Help.layout = (): FrameProps => ({ crumbs: [{ nav: 'help' }] });
