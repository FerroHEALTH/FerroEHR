// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the settings page lists the configuration by section, read-only', async ({ page }) => {
    await page.goto('/settings');
    await expect(page.getByText('[db]')).toBeVisible();
    await expect(page.getByText('postgres://***@db:5432/ferroehr')).toBeVisible();
    await capture(page, 'settings');
});
