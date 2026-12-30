// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

/** An invented extract of three composition versions, whose templates the stub CDR lists. */
const EXTRACT = readFileSync(new URL('../../fixtures/cdr/extract.json', import.meta.url), 'utf8');

test('the EHR Extract import', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Import EHR Extract' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Import EHR Extract' })).toBeVisible();
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract-missing.json',
        mimeType: 'application/json',
        buffer: Buffer.from(EXTRACT.replace('Example laboratory report.v2', 'Invented.Absent.v1')),
    });
    await capture(page, 'import-extract');
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Checked before import' })).toBeVisible();
    await expect(page.getByText('2 of 3 passed')).toBeVisible();
    await expect(page.getByText('Invented.Absent.v1 missing')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 composition versions' })).toBeDisabled();
    await capture(page, 'import-check-failed');
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract.json',
        mimeType: 'application/json',
        buffer: Buffer.from(EXTRACT),
    });
    await expect(page.getByText('The file changed. Check it again before the import.')).toBeVisible();
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('3 of 3 passed')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 composition versions' })).toBeEnabled();
    await capture(page, 'import-check');
    await page.getByRole('button', { name: 'Import 3 composition versions' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(
        page.getByText(
            'The CDR imported the EHR Extract. Some compositions in it did not pass a template or hold codes nobody checked.',
        ),
    ).toBeVisible();
});

test('a file that is no extract passes no check', async ({ page }) => {
    await page.goto('/patients/import');
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'no-extract.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"NO_EXTRACT"}'),
    });
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('0 of 3 passed')).toBeVisible();
    await expect(page.getByText('Not checked', { exact: true })).toHaveCount(2);
    await expect(page.getByText('This file is no EHR Extract of a whole EHR.')).toBeVisible();
    await expect(page.getByText(/0 composition/)).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Import', exact: true })).toBeDisabled();
    await capture(page, 'import-check-refused');
});

test.describe('in Dutch', () => {
    test.use({ locale: 'nl-NL' });

    test('the EHR Extract import says what it found', async ({ page }) => {
        await page.goto('/patients/import');
        await page.getByLabel('EHR Extract-bestand').setInputFiles({
            name: 'extract-missing.json',
            mimeType: 'application/json',
            buffer: Buffer.from(EXTRACT.replace('Example laboratory report.v2', 'Invented.Absent.v1')),
        });
        await page.getByRole('button', { name: 'Controleren', exact: true }).click();
        await expect(page.getByText('2 van 3 geslaagd')).toBeVisible();
        await expect(page.getByText('Invented.Absent.v1 ontbreekt')).toBeVisible();
        // The name of a template is as long as its author made it, and stands whole on a phone.
        const beyond = await page.getByRole('table').evaluate((table) => {
            const place = table.parentElement;
            return place ? place.scrollWidth - place.clientWidth : -1;
        });
        expect(beyond, 'the table is no wider than its card').toBe(0);
        await expect(page.getByRole('button', { name: '3 compositieversies importeren' })).toBeDisabled();
        await capture(page, 'import-check-failed-nl');
        await page.getByLabel('EHR Extract-bestand').setInputFiles({
            name: 'extract.json',
            mimeType: 'application/json',
            buffer: Buffer.from(EXTRACT),
        });
        await expect(page.getByText('Het bestand is gewijzigd. Controleer het opnieuw voor de import.')).toBeVisible();
        await page.getByRole('button', { name: 'Controleren', exact: true }).click();
        await expect(page.getByText('3 van 3 geslaagd')).toBeVisible();
        await expect(page.getByRole('button', { name: '3 compositieversies importeren' })).toBeEnabled();
        await capture(page, 'import-check-nl');
    });
});
