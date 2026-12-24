// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('a record comes back from the archive after a confirmation, and is not sent there', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('button', { name: 'More actions' }).click();
    await expect(page.getByRole('menuitem', { name: 'Archive…', exact: true })).toHaveCount(0);
    await pick(page.getByRole('menuitem', { name: 'Restore from archive…' }));
    await expect(page.getByRole('alertdialog', { name: 'Restore this EHR?' })).toBeVisible();
    await capture(page, 'restore-ehr', { fullPage: false });
    await page.getByRole('button', { name: 'Restore EHR', exact: true }).click();
    await expect(page.getByText('The CDR restored the EHR from its archive.')).toBeVisible();
});

test('a party moves to the archive after a confirmation', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('button', { name: 'More actions' }).click();
    await pick(page.getByRole('menuitem', { name: 'Archive…', exact: true }));
    await expect(page.getByRole('alertdialog', { name: 'Archive this party?' })).toBeVisible();
    await capture(page, 'archive-party', { fullPage: false });
    await page.getByRole('button', { name: 'Archive party', exact: true }).click();
    await expect(page.getByText('The CDR archived the party.')).toBeVisible();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4' })).toBeVisible();
});

test('a person is not sent to the archive, and can come back from it', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003');
    await page.getByRole('button', { name: 'More actions' }).click();
    await expect(page.getByRole('menuitem', { name: 'Restore from archive…' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'Archive…', exact: true })).toHaveCount(0);
});
