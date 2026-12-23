// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the API page names the interfaces and the SMART configuration', async ({ page }) => {
    await page.goto('/server/api');
    await expect(page.getByRole('cell', { name: 'openEHR ITS-REST' })).toBeVisible();
    await expect(page.getByText('https://auth.example.org', { exact: true })).toBeVisible();
    // No badge runs out of the card it stands in, whatever the length of a scope.
    const wide = await page
        .locator('dd')
        .evaluateAll((values) => values.filter((value) => value.scrollWidth > value.clientWidth).length);
    expect(wide).toBe(0);
    await capture(page, 'server-api');
});
