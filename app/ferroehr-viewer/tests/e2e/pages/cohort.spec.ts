// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('a cohort is counted criterion by criterion', async ({ page }) => {
    await page.goto('/queries/cohort');
    await expect(page.getByText('of 12,408 EHRs')).toBeVisible();
    const add = async (kind: string) => {
        await page.getByRole('button', { name: 'Add a criterion' }).click();
        await page.getByRole('menuitem', { name: kind }).click();
    };
    await add('Problem');
    await page.getByRole('textbox', { name: 'SNOMED CT concept' }).fill('233604007');
    await add('Result');
    await page.getByRole('textbox', { name: 'Analyte' }).fill('CRP');
    await page.getByRole('textbox', { name: 'Above' }).fill('100');
    await page.getByRole('textbox', { name: 'Unit' }).fill('mg/L');
    await add('Age');
    await page.getByRole('button', { name: 'Count', exact: true }).click();
    await expect(page.getByText('Problem is 233604007 or a subtype')).toBeVisible();
    await expect(page.getByText(/counted \d{2}:\d{2}/)).toBeVisible();
    await expect(page.getByText('CRP above 100 mg/L in the last 30 days', { exact: false })).toBeVisible();
    await expect(page.getByText('412', { exact: true })).toBeVisible();
    await expect(page.getByText('38', { exact: true })).toBeVisible();
    // The number of the whole cohort and the one of its last step.
    await expect(page.getByText('withheld', { exact: true })).toHaveCount(2);
    await expect(page.getByText('The CDR withholds a count when too few records match.')).toBeVisible();
    await expect(page.getByText(/^A result with a bound counts only where it is certain/)).toBeVisible();
    await expect(page.getByText(/^Not in any count or in the total: records that are not queryable/)).toBeVisible();
    await page.getByRole('button', { name: 'Show the AQL' }).click();
    await expect(page.getByRole('region', { name: 'AQL' })).toContainText('COUNT(DISTINCT e/ehr_id/value)');
    await capture(page, 'cohort');
});
