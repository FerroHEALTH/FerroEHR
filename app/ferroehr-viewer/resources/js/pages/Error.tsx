// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ForbiddenPage, NotFoundPage, UnavailablePage } from '@ferrohealth/ui';
import { Head, router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ViewerLayout } from '@/layouts/ViewerLayout';
import { useViewerMessages } from '@/lang';

/** The page every error renders: 403, 404, or the server unavailable; in the viewer frame. */
export default function Error({ error }: Readonly<{ error: { status: number; message: string } }>) {
    const t = useViewerMessages().error;
    const common = { at: new Date().toISOString(), requestId: usePage().props.requestId ?? undefined };
    let page: ReactNode;
    let title: string;
    if (error.status === 403) {
        title = t.forbidden;
        page = (
            <ForbiddenPage
                {...common}
                title={t.forbidden}
                description={t.forbiddenLine}
                back={{ label: t.back, href: '/' }}
            />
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
