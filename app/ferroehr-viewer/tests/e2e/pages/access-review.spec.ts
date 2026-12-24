// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access log review', async ({ page }) => {
    await page.goto('/access-log');
    await expect(page.getByRole('heading', { level: 1, name: 'Access log' })).toBeVisible();
    await expect(page.locator('#main').getByText('Jordan Sample').first()).toBeVisible();
    await expect(page.getByText('1,842').first()).toBeVisible();
    await page.getByRole('button', { name: 'Verify the chain' }).filter({ visible: true }).first().click();
    await expect(page.getByText('The access log is intact')).toBeVisible();
    await expect(page.getByRole('heading', { level: 1, name: 'Access log' })).toBeVisible();
    await capture(page, 'access-log-review');
});

test('an administrator signs a checkpoint', async ({ page }) => {
    await page.goto('/access-log');
    await expect(page.getByText('It covers the log up to record 48,213.')).toBeVisible();
    await page.getByRole('button', { name: 'Sign a checkpoint' }).click();
    await expect(page.getByText('The CDR signed a checkpoint of the access log.')).toBeVisible();
});

test('an entry is erased only with the ground a law gives', async ({ page }) => {
    await page.goto('/access-log?size=50');
    await page.getByRole('button', { name: 'Erase the entry of' }).first().click();
    const dialog = page.getByRole('alertdialog', { name: 'Erase this entry?' });
    await expect(dialog).toBeVisible();
    await dialog.getByRole('button', { name: 'Erase the entry' }).click();
    await expect(dialog.getByText('Name the law, without spaces.')).toBeVisible();
    await dialog.getByLabel('Law').fill('http://data.europa.eu/eli/reg/2016/679/oj');
    await expect(dialog.getByText('Name the law, without spaces.')).toHaveCount(0);
    await dialog.getByLabel('Provision').fill('art_17.par_1.pnt_e');
    await dialog.getByLabel('Ground in words').fill('Erasure for a legal obligation');
    await capture(page, 'access-log-erase', { fullPage: false });
    await dialog.getByRole('button', { name: 'Erase the entry' }).click();
    await expect(page.getByText('The CDR erased the entry.')).toBeVisible();
    await expect(page).toHaveURL(/size=50/);
});
