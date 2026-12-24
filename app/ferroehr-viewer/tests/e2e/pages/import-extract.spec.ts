// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the EHR Extract import', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Import EHR Extract' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Import EHR Extract' })).toBeVisible();
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract-missing.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"EXTRACT","template":"Invented.Absent.v1"}'),
    });
    await capture(page, 'import-extract');
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Checked before import' })).toBeVisible();
    await expect(page.getByText('2 of 4 passed')).toBeVisible();
    await expect(page.getByText('Invented.Absent.v1 missing')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 composition versions' })).toBeDisabled();
    await capture(page, 'import-check-failed');
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"EXTRACT"}'),
    });
    await expect(page.getByText('The file changed. Check it again before the import.')).toBeVisible();
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('4 of 4 passed')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 composition versions' })).toBeEnabled();
    await capture(page, 'import-check');
    await page.getByRole('button', { name: 'Import 3 composition versions' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('The CDR imported the EHR Extract.')).toBeVisible();
});

test('a file the CDR cannot read passes no check', async ({ page }) => {
    await page.goto('/patients/import');
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'no-extract.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"NO_EXTRACT"}'),
    });
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('0 of 4 passed')).toBeVisible();
    await expect(page.getByText('Not checked', { exact: true })).toHaveCount(3);
    await expect(page.getByText('The CDR refused the extract and named no composition in it.')).toBeVisible();
    await expect(page.getByText(/0 composition/)).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Import', exact: true })).toBeDisabled();
    await capture(page, 'import-check-refused');
});
