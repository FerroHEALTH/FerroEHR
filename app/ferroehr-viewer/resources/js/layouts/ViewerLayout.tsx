// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppShell,
    LinkProvider,
    useSessionWatch,
    type CommandSection,
    type LinkProps,
    type NavGroup,
    toast,
} from '@ferrohealth/ui';
import { Link, router, usePage } from '@inertiajs/react';
import {
    BlocksIcon,
    BookmarkIcon,
    ClockIcon,
    CodeIcon,
    ContactIcon,
    FileClockIcon,
    LanguagesIcon,
    LayersIcon,
    KeyRoundIcon,
    LayoutGridIcon,
    LifeBuoyIcon,
    LockIcon,
    ServerIcon,
    SettingsIcon,
    ShieldCheckIcon,
    SlidersHorizontalIcon,
    UsersIcon,
    UsersRoundIcon,
    WorkflowIcon,
} from 'lucide-react';
import { useEffect, type ReactNode } from 'react';

import { SandboxBand } from '@/components/SandboxBand';
import { languages, useViewerMessages } from '@/lang';
import { product, siblings } from '@/lib/brand';
import { fill } from '@/lib/format';
import { keepPage, pageFor, see } from '@/lib/return';
import { changeLanguage, isSignedIn, signOut } from '@/lib/session';
import { generalShortcuts, goToKeys } from '@/lib/shortcuts';
import { closed, offered, useReach } from '@/lib/reach';
import type { FrameCrumb } from '@/types/global';

/** An Inertia visit for every link the shell draws. Prefetch stays off. */
function InertiaLink(props: Readonly<LinkProps>) {
    return <Link {...props} />;
}

/** Whether `href` is the page `url` shows, or a page under it. */
export function within(url: string, href: string): boolean {
    const path = url.split('?')[0] ?? url;
    return href === '/' ? path === '/' : path === href || path.startsWith(`${href}/`);
}

/** The sidebar of the canvas's FerroEHR navigation, each page listed once it is built. */
function useNav(url: string): NavGroup[] {
    const t = useViewerMessages().nav;
    return [
        {
            label: t.overview,
            items: [
                {
                    title: t.dashboard,
                    href: '/',
                    icon: <LayoutGridIcon aria-hidden="true" />,
                    isActive: within(url, '/'),
                },
            ],
        },
        {
            label: t.records,
            items: [
                {
                    title: t.patients,
                    href: '/patients',
                    icon: <UsersIcon aria-hidden="true" />,
                    isActive: within(url, '/patients'),
                },
                {
                    title: t.parties,
                    href: '/parties',
                    icon: <ContactIcon aria-hidden="true" />,
                    isActive: within(url, '/parties'),
                },
            ],
        },
        {
            label: t.definitions,
            items: [
                {
                    title: t.templates,
                    href: '/templates',
                    icon: <LayersIcon aria-hidden="true" />,
                    isActive: within(url, '/templates'),
                },
                {
                    title: t.archetypes,
                    href: '/archetypes',
                    icon: <WorkflowIcon aria-hidden="true" />,
                    isActive: within(url, '/archetypes'),
                },
                {
                    title: t.terminology,
                    icon: <LanguagesIcon aria-hidden="true" />,
                    isActive: within(url, '/terminology'),
                    items: [
                        {
                            title: t.lookUp,
                            href: '/terminology',
                            isActive: (url.split('?')[0] ?? url) === '/terminology',
                        },
                        {
                            title: t.valueSets,
                            href: '/terminology/value-sets',
                            isActive: within(url, '/terminology/value-sets'),
                        },
                        {
                            title: t.hierarchy,
                            href: '/terminology/hierarchy',
                            isActive: within(url, '/terminology/hierarchy'),
                        },
                    ],
                },
            ],
        },
        {
            label: t.queries,
            items: [
                {
                    title: t.build,
                    href: '/queries/build',
                    icon: <BlocksIcon aria-hidden="true" />,
                    isActive: within(url, '/queries/build'),
                },
                {
                    title: t.aql,
                    href: '/queries/aql',
                    icon: <CodeIcon aria-hidden="true" />,
                    isActive: within(url, '/queries/aql'),
                },
                {
                    title: t.cohort,
                    href: '/queries/cohort',
                    icon: <UsersRoundIcon aria-hidden="true" />,
                    isActive: within(url, '/queries/cohort'),
                },
                {
                    title: t.storedQueries,
                    href: '/queries/stored',
                    icon: <BookmarkIcon aria-hidden="true" />,
                    isActive: within(url, '/queries/stored'),
                },
            ],
        },
        {
            label: t.console,
            items: [
                {
                    title: t.server,
                    icon: <ServerIcon aria-hidden="true" />,
                    isActive: within(url, '/server'),
                    defaultOpen: within(url, '/server'),
                    items: [
                        { title: t.serverOverview, href: '/server', isActive: url.split('?')[0] === '/server' },
                        { title: t.serverHealth, href: '/server/health', isActive: within(url, '/server/health') },
                        { title: t.serverMetrics, href: '/server/metrics', isActive: within(url, '/server/metrics') },
                        { title: t.serverLogging, href: '/server/logging', isActive: within(url, '/server/logging') },
                        { title: t.serverApi, href: '/server/api', isActive: within(url, '/server/api') },
                        {
                            title: t.serverActivity,
                            href: '/server/activity',
                            isActive: within(url, '/server/activity'),
                        },
                        {
                            title: t.serverIntegrity,
                            href: '/server/integrity',
                            isActive: within(url, '/server/integrity'),
                        },
                        {
                            title: t.serverRepository,
                            href: '/server/repository',
                            isActive: within(url, '/server/repository'),
                        },
                        {
                            title: t.serverIdentity,
                            href: '/server/identity',
                            isActive: within(url, '/server/identity'),
                        },
                    ],
                },
                {
                    title: t.audit,
                    icon: <ShieldCheckIcon aria-hidden="true" />,
                    isActive: within(url, '/audit'),
                    defaultOpen: within(url, '/audit'),
                    items: [
                        {
                            title: t.auditRecords,
                            href: '/audit',
                            isActive: within(url, '/audit') && !within(url, '/audit/delivery'),
                        },
                        {
                            title: t.auditDelivery,
                            href: '/audit/delivery',
                            isActive: within(url, '/audit/delivery'),
                        },
                    ],
                },
                {
                    title: t.accessLog,
                    href: '/access-log',
                    icon: <FileClockIcon aria-hidden="true" />,
                    isActive: within(url, '/access-log'),
                },
                {
                    title: t.accessPolicy,
                    icon: <LockIcon aria-hidden="true" />,
                    isActive: within(url, '/access-policy'),
                    defaultOpen: within(url, '/access-policy'),
                    items: [
                        {
                            title: t.policy,
                            href: '/access-policy',
                            isActive: url.split('?')[0] === '/access-policy',
                        },
                        {
                            title: t.grants,
                            href: '/access-policy/grants',
                            isActive: within(url, '/access-policy/grants'),
                        },
                        {
                            title: t.registers,
                            href: '/access-policy/registers',
                            isActive: within(url, '/access-policy/registers'),
                        },
                        {
                            title: t.auditCategories,
                            href: '/access-policy/audit-categories',
                            isActive: within(url, '/access-policy/audit-categories'),
                        },
                        {
                            title: t.accessDelay,
                            href: '/access-policy/access-delay',
                            isActive: within(url, '/access-policy/access-delay'),
                        },
                    ],
                },
                {
                    title: t.retention,
                    href: '/retention',
                    icon: <ClockIcon aria-hidden="true" />,
                    isActive: within(url, '/retention'),
                },
            ],
        },
    ];
}

/** The ⌘K menu's pages: every sidebar page, Settings, Preferences and Help, by its title. */
function useCommands(nav: readonly NavGroup[]): CommandSection[] {
    const reach = useReach();
    const t = useViewerMessages().nav;
    const pages = nav.map((group) => ({
        heading: group.label ?? '',
        entries: group.items.flatMap((item) =>
            item.items
                ? item.items.map((entry) => ({
                      id: entry.href,
                      title: entry.title,
                      href: entry.href,
                      icon: item.icon,
                  }))
                : [
                      {
                          id: item.href,
                          title: item.title,
                          href: item.href,
                          icon: item.icon,
                      },
                  ],
        ),
    }));
    return [
        ...pages,
        {
            heading: t.help,
            entries: [
                ...(closed('/settings', reach)
                    ? []
                    : [
                          {
                              id: '/settings',
                              title: t.settings,
                              href: '/settings',
                              icon: <SettingsIcon aria-hidden="true" />,
                          },
                      ]),
                {
                    id: '/preferences',
                    title: t.preferences,
                    href: '/preferences',
                    icon: <SlidersHorizontalIcon aria-hidden="true" />,
                },
                {
                    id: '/your-access',
                    title: t.yourAccess,
                    href: '/your-access',
                    icon: <KeyRoundIcon aria-hidden="true" />,
                },
                {
                    id: '/help',
                    title: t.help,
                    href: '/help',
                    icon: <LifeBuoyIcon aria-hidden="true" />,
                },
            ],
        },
    ];
}

/** The sidebar's foot link the page at `url` belongs to. */
function footLink(url: string): 'settings' | 'help' | undefined {
    if (within(url, '/settings')) return 'settings';
    return within(url, '/help') ? 'help' : undefined;
}

/** The viewer frame around every page of a signed-in user. */
export function ViewerLayout({ crumbs = [], children }: Readonly<{ crumbs?: FrameCrumb[]; children: ReactNode }>) {
    const page = usePage();
    const { user, session, locale, site, preferences, notice, cdr, product: build } = page.props;
    const t = useViewerMessages();
    const reach = useReach();
    const nav = offered(useNav(page.url), reach);
    useEffect(() => {
        const words = notice ? t.notices[notice] : undefined;
        if (words) toast(words);
    }, [notice, t.notices]);
    const key = user?.key ?? null;
    useEffect(() => {
        // The entry is taken on whatever page the user lands, so it never outlives one sign-in.
        const back = key === null ? null : pageFor(key);
        see(page.url, key);
        if (back !== null && page.url === '/') router.visit(back, { replace: true });
    }, [page.url, key]);
    useSessionWatch({
        session: session ?? null,
        isSignedIn,
        onEnded: () => {
            keepPage();
            window.location.assign('/session-expired');
        },
    });
    return (
        <LinkProvider link={InertiaLink}>
            <AppShell
                product={product}
                products={siblings(site?.products ?? [])}
                organisation={site?.organisation ?? ''}
                nav={nav}
                links={{
                    settingsHref: closed('/settings', reach) ? undefined : '/settings',
                    helpHref: '/help',
                    active: footLink(page.url),
                }}
                account={{
                    viewer: user
                        ? {
                              kind: 'person',
                              user: {
                                  name: user.name ?? t.via[user.via],
                                  role: t.via[user.via],
                              },
                              profileHref: site?.profile_url ?? '/preferences',
                              signOut: signOut(),
                          }
                        : { kind: 'visitor', signInHref: '/sign-in' },
                    preferencesHref: '/preferences',
                    languages,
                    language: locale ?? 'en',
                    onLanguageChange: changeLanguage,
                }}
                status={
                    cdr
                        ? cdr.state === 'up'
                            ? { tone: 'ok', label: t.status.up }
                            : { tone: 'bad', label: t.status.down }
                        : undefined
                }
                crumbs={crumbs.map((crumb) => ({
                    href: crumb.href,
                    title: 'nav' in crumb ? t.nav[crumb.nav] : crumb.title,
                }))}
                commands={useCommands(nav)}
                shortcuts={[
                    {
                        heading: t.shortcuts.general,
                        shortcuts: generalShortcuts(t.shortcuts),
                    },
                ]}
                goTo={goToKeys(t.shortcuts)}
                singleKeyShortcuts={preferences?.singleKeyShortcuts ?? true}
                onNavigate={(href) => router.visit(href)}
                notice={
                    cdr?.state === 'up' && cdr.sandbox ? (
                        <SandboxBand sandbox={cdr.sandbox} locale={locale ?? 'en'} />
                    ) : undefined
                }
            >
                {children}
                <footer className="mt-auto text-xs text-muted-foreground">
                    {fill(t.foot.line, {
                        version: build.version,
                        manufacturer: build.manufacturer,
                    })}
                    {' · '}
                    <Link href="/help#about" className="underline underline-offset-3 hover:text-foreground">
                        {t.foot.about}
                    </Link>
                </footer>
            </AppShell>
        </LinkProvider>
    );
}
