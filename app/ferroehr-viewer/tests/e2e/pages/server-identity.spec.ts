// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('a refused identity message is settled with a reason', async ({ page }) => {
    await page.goto('/server/identity');
    await expect(page.getByText('merge-of-two-records').filter({ visible: true })).toBeVisible();
    await capture(page, 'server-identity');
    await page.getByRole('button', { name: 'Settle…' }).first().click();
    const dialog = page.getByRole('alertdialog');
    await dialog.getByLabel('Reason').fill('The registry corrected the identity in a later message.');
    await dialog.getByRole('button', { name: 'Settle', exact: true }).click();
    await expect(page.getByText('The message is settled.')).toBeVisible();
});
