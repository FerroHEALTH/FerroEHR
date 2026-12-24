// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the activity page reads what the CDR does now from its gauges', async ({ page }) => {
    await page.goto('/server/activity');
    await expect(page.getByRole('cell', { name: 'runtime' })).toBeVisible();
    await expect(page.getByText('8 worker threads', { exact: false })).toBeVisible();
    await capture(page, 'server-activity');
});
