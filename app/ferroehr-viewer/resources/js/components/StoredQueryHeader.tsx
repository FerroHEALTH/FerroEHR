// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { buttonVariants, PageHeader, PageTabs, useFormat, useLocale } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';
import { CodeIcon, PlayIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { storedHref } from '@/lib/stored';
import type { Part, StoredDetail } from '@/types/view';

/** The views of one stored query, each a page of its own. */
export type StoredView = 'definition' | 'run' | 'versions';

/**
 * The head of a stored query's pages: its name, its qualified name, how many versions it has and when
 * its latest was saved, the one primary action, and the tabs of its views. A failed read draws its
 * failure above the tabs.
 */
export function StoredQueryHeader({
    query,
    active,
    primary,
}: Readonly<{ query: Part<StoredDetail>; active: StoredView; primary?: ReactNode }>) {
    const t = useViewerMessages().stored;
    const { number, moment } = useFormat();
    const locale = useLocale();
    if (query.state === 'failed') return <FailureNote failure={query.failure} />;
    const { qualified, name, versions } = query.value;
    const latest = versions[0];
    return (
        <div className="flex flex-col gap-4">
            <PageHeader
                title={name}
                description={fill(t.facts, {
                    qualified,
                    versions: counted(locale, versions.length, t.versionCount, number(versions.length)),
                    saved: latest ? moment(latest.saved) : '',
                })}
                secondary={
                    <Link
                        href={`/queries/aql?from=${encodeURIComponent(qualified)}`}
                        className={buttonVariants({ variant: 'outline' })}
                    >
                        <CodeIcon aria-hidden="true" />
                        {t.openInQuery}
                    </Link>
                }
                primary={
                    primary ?? (
                        <Link href={storedHref(qualified, 'run')} className={buttonVariants()}>
                            <PlayIcon aria-hidden="true" />
                            {t.run}
                        </Link>
                    )
                }
            />
            <PageTabs
                label={t.views}
                tabs={[
                    { title: t.definition, href: storedHref(qualified), isActive: active === 'definition' },
                    { title: t.run, href: storedHref(qualified, 'run'), isActive: active === 'run' },
                    {
                        title: t.versions,
                        href: storedHref(qualified, 'versions'),
                        isActive: active === 'versions',
                        count: versions.length,
                    },
                ]}
            />
        </div>
    );
}

/** The breadcrumb of a stored query's pages: the list, then the query by its name. */
export function storedCrumbs(query: Part<StoredDetail>): {
    crumbs: ({ nav: 'storedQueries'; href: string } | { title: string })[];
} {
    return {
        crumbs: [
            { nav: 'storedQueries', href: '/queries/stored' },
            ...(query.state === 'read' ? [{ title: query.value.name }] : []),
        ],
    };
}
