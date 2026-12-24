// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('the contributions of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Contributions', exact: true }).click();
    await expect(page.getByText('Last 30 days: 10 contributions')).toBeVisible();
    await expect(page.getByText('EHR status', { exact: true })).toBeVisible();
    await capture(page, 'record-contributions');
    await page.getByRole('button', { name: 'Change type' }).click();
    await pick(page.getByRole('option', { name: /Amendment/ }));
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
    await expect(page.getByRole('cell', { name: 'Dr Pat Example' })).toHaveCount(1);
    await capture(page, 'record-contributions-narrowed');
});
