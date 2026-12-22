// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the server health names each check', async ({ page }) => {
    await page.goto('/server/health');
    await expect(page.getByText('The CDR answers')).toBeVisible();
    await expect(page.getByText('4 of 5 checks pass').or(page.getByText('All 5 checks pass'))).toBeVisible();
    await expect(page.getByRole('cell', { name: '380 ms, queue 12' })).toBeVisible();
    await capture(page, 'server-health');
});
