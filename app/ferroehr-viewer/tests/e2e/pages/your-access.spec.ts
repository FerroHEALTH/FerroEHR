// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('each scope of the session is said in words', async ({ page }) => {
    await page.goto('/preferences');
    await page.getByRole('link', { name: 'See your access' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Your access' })).toBeVisible();
    await expect(page.locator('#main').getByText('Signed in with FerroSMART')).toBeVisible();
    await expect(page.getByText('every composition of the patients you may see')).toBeVisible();
    await expect(page.getByText('You are asked to choose a patient when you sign in.')).toBeVisible();
    await expect(page.getByText('The CDR gives this scope no meaning.')).toBeVisible();
    await capture(page, 'your-access');
});
