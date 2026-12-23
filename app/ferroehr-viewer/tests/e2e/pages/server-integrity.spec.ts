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
