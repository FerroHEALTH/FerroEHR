// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access settings of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Access', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Mental health notes hidden' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Restriction on mental health notes' })).toBeVisible();
    await expect(page.getByText('The record is marked restricted since', { exact: false })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'A relative on the staff' })).toBeVisible();
    await capture(page, 'record-access');
});

test('new access settings are committed with a note', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access');
    await page.getByRole('link', { name: 'Edit settings' }).click();
    await expect(page.getByRole('heading', { name: 'Commit new access settings' })).toBeVisible();
    await page.getByRole('button', { name: 'Remove directive 2' }).click();
    await page.getByRole('button', { name: 'Add a directive' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a directive' });
    await dialog.getByLabel('Name').fill('Share everything with the GP');
    await dialog.getByRole('button', { name: 'Add', exact: true }).click();
    await page.getByLabel('Note').fill('Patient asked on the phone to share everything with the GP.');
    await capture(page, 'record-access-edit');
    await page.getByRole('button', { name: 'Commit version 3' }).click();
    await expect(page.getByText('The CDR saved the new version of the access settings.')).toBeVisible();
});
