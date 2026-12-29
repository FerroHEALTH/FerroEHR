// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

/** The viewer over a CDR whose management endpoints are switched off (`playwright.config.ts`). */
const VIEWER = 'http://127.0.0.1:8020';

test.describe('a CDR with its management endpoints off', () => {
    test.use({ storageState: { cookies: [], origins: [] } });

    test('each server page names the setting, and no error', async ({ page }) => {
        await page.goto(`${VIEWER}/sign-in`);
        await page.getByLabel('Username').fill('synthetic-user');
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
        for (const [name, setting, missing] of [
            ['', 'status = "admin_only"', 'the full status, the detail of each check, and the build'],
            ['/health', 'health = "admin_only"', 'the detail of each check'],
            ['/metrics', 'metrics = "admin_only"', 'the metrics'],
            ['/activity', 'metrics = "admin_only"', 'the metrics'],
            ['/logging', 'loggers = "admin_only"', 'the log levels'],
            ['/api', 'info = "admin_only"', 'the build'],
            ['/repository', 'env = "admin_only"', 'the identity'],
        ] as const) {
            await page.goto(`${VIEWER}/server${name}`);
            await expect(page.getByText(`Switched off in the CDR: ${missing}`, { exact: true })).toHaveCount(1);
            await expect(page.getByText(setting, { exact: false })).toBeVisible();
            await expect(page.getByText('The CDR refused this read.')).toHaveCount(0);
            await capture(page, `server-off${name.replace('/', '-')}`);
        }
        // The public readiness answers all the same: each check with its state, by one word on both pages.
        await page.goto(`${VIEWER}/server`);
        await expect(page.getByText('Ready, degraded', { exact: true })).toBeVisible();
        await page.goto(`${VIEWER}/server/health`);
        await expect(page.getByText('Ready, degraded', { exact: true })).toBeVisible();
        await expect(page.getByText('4 of 5 checks pass, 1 degraded')).toBeVisible();
    });
});
