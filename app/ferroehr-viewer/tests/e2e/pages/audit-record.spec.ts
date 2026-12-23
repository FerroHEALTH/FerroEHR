// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('one audit record', async ({ page }) => {
    await page.goto('/audit');
    await page.locator('a[href^="/audit/access-log-"]').filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: /composition_get/ })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('Destination Role ID').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('SYN-000-4821')).toHaveCount(0);
    await expect(page.getByText('Reading this record is itself logged.')).toBeVisible();
    await capture(page, 'audit-record');
});
