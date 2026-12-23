// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test("a value set's page", async ({ page }) => {
    await page.goto('/terminology/value-sets/composition_category');
    await expect(page.getByRole('heading', { level: 1, name: 'composition_category' })).toBeVisible();
    await expect(page.getByText('openehr · version 3.1.0 · 4 codes')).toBeVisible();
    await page.getByLabel('Code', { exact: true }).fill('249');
    await page.getByRole('button', { name: 'Check' }).click();
    await expect(page.getByText('Not in this value set')).toBeVisible();
    await page.getByLabel('Code', { exact: true }).fill('433');
    await page.getByRole('button', { name: 'Check' }).click();
    await expect(page.getByText('In this value set', { exact: true })).toBeVisible();
    await capture(page, 'value-set');
});
