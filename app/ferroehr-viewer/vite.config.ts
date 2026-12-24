// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import inertia from '@inertiajs/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { defineConfig, lazyPlugins } from 'vite-plus';

export default defineConfig({
    lint: {
        ignorePatterns: ['public/**', 'bootstrap/ssr/**', 'storage/**', 'target/**', 'tests/fixtures/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
    },
    // The Playwright journeys under tests/e2e run apart, with `npm run test:e2e`, in CI only.
    test: {
        include: ['resources/js/**/*.test.{ts,tsx}', 'tests/served/**/*.test.ts'],
        // The bundle takes this alias from the Laravel plugin, which the unit tests run without.
        alias: { '@': new URL('./resources/js', import.meta.url).pathname },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: [
            '**/*.md',
            'resources/views/**',
            'public/**',
            'storage/**',
            'target/**',
            '*.toml',
            'tests/fixtures/**',
        ],
    },
    // The unit tests run the components alone: no dev server, no bundle, no SSR.
    plugins: lazyPlugins(() => (process.env.VITEST === undefined ? app() : [react()])),
    server: { host: 'localhost', watch: { ignored: ['**/storage/**', '**/target/**'] } },
});

/** The plugins that serve and build the viewer's pages. */
function app() {
    return [
        laravel({ input: 'resources/js/app.tsx', refresh: ['resources/views/**'], detectTls: false }),
        // The SSR server answers the viewer on loopback only.
        inertia({ ssr: { host: '127.0.0.1', port: 13714, sourcemap: false } }),
        react(),
        // One self-contained SSR bundle: `node bootstrap/ssr/app.js` runs without node_modules.
        { name: 'ferroehr:ssr-bundle', config: () => ({ ssr: { noExternal: true } }) },
        tailwindcss(),
    ];
}
