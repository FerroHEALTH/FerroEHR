// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the logging page changes the filter and resets it', async ({ page }) => {
    await page.goto('/server/logging');
    await expect(page.getByRole('cell', { name: 'ferroehr::aql' })).toBeVisible();
    await capture(page, 'server-logging');
    await page.getByLabel('Filter').fill('info,ferroehr=debug');
    await page.getByRole('button', { name: 'Apply' }).click();
    await expect(page.getByText('The CDR logs with the new filter.')).toBeVisible();
    await page.getByRole('button', { name: 'Reset to configured' }).click();
    await expect(page.getByText('The CDR logs with its configured filter again.')).toBeVisible();
});
