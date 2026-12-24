// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { defineConfig, devices } from '@playwright/test';

import { userOf } from './tests/e2e/user';

// The viewer over the stub CDR of `tests/e2e/cdr.ts`, which answers the invented fixtures
// under `tests/fixtures/cdr/`, signed in at the loopback provider of `tests/e2e/provider.ts`.
// It runs in CI only: no browser runs on a shared machine. The screenshots under `screens/` are
// the pages a reviewer checks against the design, and the book's and the README's pictures.

/** The environment of a viewer on `port` that reads the file `config`. */
const viewer = (port: number, config: string) => ({
    APP_ENV: 'production',
    APP_DEBUG: 'false',
    APP_URL: `http://127.0.0.1:${port}`,
    APP_KEY: 'base64:c3ludGhldGljLXNjcmVlbnMta2V5LTMyLWJ5dGVzISE=',
    SERVER_HOST: '127.0.0.1',
    SERVER_PORT: `${port}`,
    INERTIA_SSR: 'false',
    OTEL_SDK_DISABLED: 'true',
    FERROEHR_VIEWER_CONFIG: config,
});

export default defineConfig({
    testDir: 'tests/e2e',
    outputDir: 'test-results',
    // One worker for each screen: the screens run side by side, and each keeps its tests in order, in
    // a session of its own.
    fullyParallel: false,
    workers: 3,
    forbidOnly: true,
    reporter: [['list'], ['html', { open: 'never' }]],
    use: { baseURL: 'http://127.0.0.1:8000', trace: 'retain-on-failure' },
    projects: [
        { name: 'sign-in', testMatch: /sign-in\.setup\.ts/ },
        {
            name: 'desktop',
            use: {
                ...devices['Desktop Chrome'],
                viewport: { width: 1440, height: 900 },
                storageState: userOf('desktop'),
            },
            workers: 1,
            dependencies: ['sign-in'],
        },
        {
            name: 'desktop-dark',
            use: {
                ...devices['Desktop Chrome'],
                viewport: { width: 1440, height: 900 },
                colorScheme: 'dark',
                storageState: userOf('desktop-dark'),
            },
            workers: 1,
            dependencies: ['sign-in'],
        },
        {
            name: 'phone',
            use: { ...devices['Pixel 7'], storageState: userOf('phone') },
            workers: 1,
            dependencies: ['sign-in'],
        },
    ],
    webServer: [
        {
            command: 'node tests/e2e/provider.ts',
            url: 'http://127.0.0.1:18090/up',
            timeout: 30_000,
            reuseExistingServer: false,
        },
        {
            command: 'node tests/e2e/cdr.ts',
            url: 'http://127.0.0.1:18080/up',
            timeout: 30_000,
            reuseExistingServer: false,
        },
        {
            command: 'cargo run --locked -p ferroehr-viewer',
            url: 'http://127.0.0.1:8000/up',
            timeout: 600_000,
            reuseExistingServer: false,
            env: viewer(8000, 'tests/e2e/viewer.toml'),
        },
        {
            // The same viewer over a CDR that has its management endpoints switched off: the stub
            // answers nothing below this address, as a CDR does for an endpoint it does not mount.
            command: 'cargo run --locked -p ferroehr-viewer',
            url: 'http://127.0.0.1:8020/up',
            timeout: 600_000,
            reuseExistingServer: false,
            env: {
                ...viewer(8020, 'tests/e2e/viewer.toml'),
                FERROEHR_VIEWER__CDR__MANAGEMENT_BASE_URL: 'http://127.0.0.1:18080/closed/',
            },
        },
        {
            // The hosted sandbox's own file, for its sign-in page alone: no test signs in here, so
            // nothing calls the public CDR the file names.
            command: 'cargo run --locked -p ferroehr-viewer',
            url: 'http://127.0.0.1:8010/up',
            timeout: 600_000,
            reuseExistingServer: false,
            env: viewer(8010, '../../deploy/hosted/ferroehr-viewer.sandbox.toml'),
        },
    ],
});
