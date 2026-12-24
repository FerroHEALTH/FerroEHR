// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('the directory of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Directory', exact: true }).click();
    await page.getByRole('textbox', { name: 'Show one folder by path' }).fill('/Episodes/Admission 16 Dec 2026');
    await page.getByRole('button', { name: 'Show', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Admission note' })).toBeVisible();
    await expect(page).toHaveURL(/folder=0\.0$/);
    await capture(page, 'record-directory');
    await page.getByRole('button', { name: 'Restore…' }).first().click();
    await expect(page.getByRole('alertdialog', { name: 'Restore version 2?' })).toHaveCSS('opacity', '1');
    await capture(page, 'record-directory-restore');
    await page.getByRole('button', { name: 'Restore', exact: true }).click();
    await expect(page.getByText('The CDR saved the older version as a new one.')).toBeVisible();
});

test('the directory of a record is edited', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/directory');
    await page.getByRole('link', { name: 'Edit the directory' }).click();
    const names = page.getByRole('textbox', { name: 'Folder name' });
    await expect(names).toHaveCount(4);
    await page.getByRole('button', { name: 'Move this folder: Correspondence', exact: true }).click();
    await pick(page.getByRole('menuitem', { name: 'Move up' }));
    await expect(names.first()).toHaveValue('Correspondence');
    await page.getByRole('button', { name: 'Add a top folder' }).click();
    await page.getByRole('textbox', { name: 'Reason' }).fill('Added a folder for the research consent forms.');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page.getByText('Name this folder.')).toBeVisible();
    await names.last().fill('Research consent');
    await expect(page.getByText('Name this folder.')).toHaveCount(0);
    await capture(page, 'record-directory-edit');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page.getByText('The CDR saved the new version of the directory.')).toBeVisible();
});
