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
        for (const [name, setting] of [
            ['', 'status = "admin_only"'],
            ['/health', 'health = "admin_only"'],
            ['/metrics', 'metrics = "admin_only"'],
            ['/activity', 'metrics = "admin_only"'],
            ['/logging', 'loggers = "admin_only"'],
            ['/api', 'info = "admin_only"'],
            ['/repository', 'env = "admin_only"'],
        ] as const) {
            await page.goto(`${VIEWER}/server${name}`);
            await expect(page.getByText('This part of the CDR is switched off')).toHaveCount(1);
            await expect(page.getByText(setting, { exact: false })).toBeVisible();
            await expect(page.getByText('The CDR refused this read.')).toHaveCount(0);
            await capture(page, `server-off${name.replace('/', '-')}`);
        }
        // The public readiness answers all the same: each check with its state.
        await page.goto(`${VIEWER}/server/health`);
        await expect(page.getByText('4 of 5 checks pass, 1 degraded')).toBeVisible();
    });
});
