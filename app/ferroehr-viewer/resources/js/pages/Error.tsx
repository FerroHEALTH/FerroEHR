// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ForbiddenPage, NotFoundPage, UnavailablePage } from '@ferrohealth/ui';
import { Head, Link, router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ViewerLayout } from '@/layouts/ViewerLayout';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/** The role a refused page needs and the user's own, where the CDR names them (`cdr::NeededRole`). */
type Needed = { role: string; held: string[] };

/** The page every error renders: 403, 404, or the server unavailable; in the viewer frame. */
export default function Error({
    error,
    needed,
}: Readonly<{ error: { status: number; message: string }; needed?: Needed }>) {
    const t = useViewerMessages().error;
    const common = { at: new Date().toISOString(), requestId: usePage().props.requestId ?? undefined };
    let page: ReactNode;
    let title: string;
    if (error.status === 403) {
        title = t.forbidden;
        page = (
            <div className="flex flex-col items-center gap-2">
                <ForbiddenPage
                    {...common}
                    title={t.forbidden}
                    description={
                        needed
                            ? fill(t.neededRole, {
                                  role: needed.role,
                                  held:
                                      needed.held.length === 0
                                          ? t.noRole
                                          : fill(t.held, { roles: needed.held.join(', ') }),
                              })
                            : t.forbiddenLine
                    }
                    back={{ label: t.back, href: '/' }}
                />
                <Link href="/help" className="text-primary text-sm underline underline-offset-4">
                    {t.help}
                </Link>
            </div>
        );
    } else if (error.status === 404) {
        title = t.notFound;
        page = (
            <NotFoundPage
                {...common}
                title={t.notFound}
                description={t.notFoundLine}
                links={[{ label: t.back, href: '/' }]}
            />
        );
    } else {
        title = t.unavailable;
        page = (
            <UnavailablePage
                {...common}
                code={error.status === 500 ? 500 : 503}
                title={t.unavailable}
                description={t.unavailableLine}
                onRetry={() => router.reload()}
            />
        );
    }
    const body = (
        <>
            <Head title={title} />
            {page}
        </>
    );
    return <ViewerLayout crumbs={[{ title }]}>{body}</ViewerLayout>;
}
