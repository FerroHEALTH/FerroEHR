// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import '../css/app.css';
import { withConsolePage } from '@ferrohealth/ui';
import { createInertiaApp, type ResolvedComponent } from '@inertiajs/react';

import { ViewerLayout } from '@/layouts/ViewerLayout';
import { LocaleLayout } from '@/layouts/LocaleLayout';

type PageModule = { default: ResolvedComponent };

const pages = import.meta.glob<PageModule>('./pages/**/*.tsx');

void createInertiaApp({
    serverHead: true,
    progress: { color: 'var(--primary)' },
    defaults: {
        visitOptions: (_href, options) => ({ headers: withConsolePage(options.headers, window.location) }),
    },
    resolve: async (name) => {
        const page = pages[`./pages/${name}.tsx`];
        if (!page) {
            throw new Error(`Page not found: ${name}`);
        }
        return (await page()).default;
    },
    // The sign-in pages and the error page stand outside the viewer frame.
    layout: (name) => (name === 'Error' || name.startsWith('Auth/') ? LocaleLayout : [LocaleLayout, ViewerLayout]),
});
