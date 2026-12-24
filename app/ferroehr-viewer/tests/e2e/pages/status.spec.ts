// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the status of a record and its versions', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Status', exact: true }).click();
    await expect(page.getByText('Queryable set to yes')).toBeVisible();
    await expect(page.getByText('example.cdr', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    // The first version is the person's own (`PARTY_SELF`), never the system's.
    await expect(page.getByText('The patient', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Migration › Batch', { exact: false })).toBeVisible();
    await capture(page, 'record-status');
});

test('a new version of the status is saved from the sheet', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('button', { name: 'Edit status' }).click();
    await expect(page.getByRole('dialog', { name: 'Edit EHR status' })).toBeVisible();
    await expect(page.getByText('Saves as version 4, replacing version 3.')).toBeVisible();
    await page.getByLabel('Reason for the change').fill('Data repair finished, record back in queries.');
    await capture(page, 'record-status-edit', { fullPage: false });
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByText('The CDR saved the new version of the EHR status.')).toBeVisible();
    await expect(page.getByRole('dialog')).toBeHidden();
    await capture(page, 'record-status-saved', { fullPage: false });
});
