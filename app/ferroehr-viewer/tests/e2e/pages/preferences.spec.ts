// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the preferences page', async ({ page }) => {
    await page.goto('/preferences');
    await expect(page.getByRole('heading', { level: 1, name: 'Preferences' })).toBeVisible();
    await capture(page, 'preferences');
});

test('a saved preference is confirmed', async ({ page }) => {
    await page.goto('/preferences');
    await page.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your preferences are saved in this browser.')).toBeVisible();
    await capture(page, 'toast', { fullPage: false });
});
