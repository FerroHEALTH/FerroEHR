// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access log review', async ({ page }) => {
    await page.goto('/access-log');
    await expect(page.getByRole('heading', { level: 1, name: 'Access log' })).toBeVisible();
    await expect(page.locator('#main').getByText('Jordan Sample').first()).toBeVisible();
    await expect(page.getByRole('button', { name: /next/i }).first()).toBeEnabled();
    await expect(page.getByText('ferroehr access-log verify')).toBeVisible();
    await expect(page.getByText('ferroehr access-log checkpoint')).toBeVisible();
    await expect(page.getByText('ferroehr access-log erase')).toBeVisible();
    await capture(page, 'access-log-review');
});
