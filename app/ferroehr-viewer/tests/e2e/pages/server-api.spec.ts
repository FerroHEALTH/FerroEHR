// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the API page names the interfaces and the SMART configuration', async ({ page }) => {
    await page.goto('/server/api');
    await expect(page.getByRole('cell', { name: 'openEHR ITS-REST' })).toBeVisible();
    await expect(page.getByText('https://auth.example.org', { exact: true })).toBeVisible();
    await capture(page, 'server-api');
});
