// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the audit delivery, and a retry of every parked record', async ({ page }) => {
    await page.goto('/audit/delivery');
    await expect(page.getByRole('heading', { level: 1, name: 'Audit delivery' })).toBeVisible();
    await expect(page.getByText('arr.acme.example:6514')).toBeVisible();
    await expect(page.getByText('The repository did not answer in time.')).toBeVisible();
    await expect(page.getByText('The repository refused it')).toBeVisible();
    await expect(page.getByText('for 90 days.')).toBeVisible();
    await capture(page, 'audit-delivery');
    await page.getByRole('button', { name: 'Retry all now' }).filter({ visible: true }).first().click();
    await expect(page.getByText('The CDR offers every parked record again.')).toBeVisible();
});
