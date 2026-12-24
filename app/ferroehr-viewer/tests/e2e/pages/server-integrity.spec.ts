// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the integrity check names each version whose copies disagree', async ({ page }) => {
    await page.goto('/server/integrity');
    await page.getByRole('button', { name: 'Verify now' }).click();
    await expect(page.getByText('Mismatches found')).toBeVisible();
    await expect(page.getByText('content_differs')).toBeVisible();
    await capture(page, 'server-integrity');
});

test('a sweep that read no version does not pass', async ({ page }) => {
    await page.goto('/server/integrity');
    await page.getByRole('radio', { name: 'One EHR' }).click();
    await page.getByLabel('EHR id').fill('00000000-0000-4000-8000-000000000000');
    await page.getByRole('button', { name: 'Verify now' }).click();
    await expect(page.getByText('Nothing to check')).toBeVisible();
    await expect(page.getByText('Passed')).toHaveCount(0);
    await capture(page, 'server-integrity-nothing');
});
