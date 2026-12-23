// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('retention', async ({ page }) => {
    await page.goto('/retention');
    await expect(page.getByRole('heading', { level: 1, name: 'Retention' })).toBeVisible();
    await expect(page.getByText('WGBO art. 7:454 lid 3 BW, minors').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('30 years').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Robin Example' })).toBeVisible();
    await capture(page, 'retention');
});
