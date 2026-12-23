// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access log review', async ({ page }) => {
    await page.goto('/access-log');
    await expect(page.getByRole('heading', { level: 1, name: 'Access log' })).toBeVisible();
    await expect(page.locator('#main').getByText('Jordan Sample').first()).toBeVisible();
    await expect(page.getByText('1,842').first()).toBeVisible();
    await page.getByRole('button', { name: 'Verify the chain' }).filter({ visible: true }).first().click();
    await expect(page.getByText('The access log is intact')).toBeVisible();
    await expect(page.getByRole('heading', { level: 1, name: 'Access log' })).toBeVisible();
    await capture(page, 'access-log-review');
});
