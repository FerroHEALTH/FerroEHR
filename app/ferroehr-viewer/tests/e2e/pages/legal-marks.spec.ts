// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

test('the legal marks of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/legal-marks');
    await expect(page.getByRole('heading', { name: 'Restriction of processing' })).toBeVisible();
    await expect(page.getByText('Accuracy contested by the person')).toBeVisible();
    await expect(page.getByText('Stands', { exact: true })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Laboratory results' })).toBeVisible();
    await capture(page, 'record-legal-marks');
    await page.getByRole('button', { name: 'Place a restriction' }).click();
    const restrict = page.getByRole('alertdialog', { name: 'Place a restriction of processing' });
    await restrict.getByLabel('Covers').click();
    await choose(page.getByRole('option', { name: /^Admission note/ }));
    await expect(page.getByRole('listbox')).toBeHidden();
    await restrict.getByLabel('Ground').click();
    await choose(page.getByRole('option', { name: 'Accuracy contested by the person' }));
    await expect(page.getByRole('listbox')).toBeHidden();
    await restrict.getByLabel('Note').fill('Contested at the desk');
    await restrict.getByLabel('Ground').hover();
    await capture(page, 'record-legal-marks-restrict', { fullPage: false });
    await restrict.getByRole('button', { name: 'Place restriction' }).click();
    await expect(page.getByText('The CDR placed the restriction.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Hold a composition' }).click();
    const hold = page.getByRole('alertdialog', { name: 'Hold a composition from the person' });
    await hold.getByLabel('Composition').click();
    await choose(page.getByRole('option', { name: /^Laboratory results/ }));
    await expect(page.getByRole('listbox')).toBeHidden();
    await hold.getByLabel('Basis').fill('Result to be discussed in person');
    await hold.getByLabel('Until').fill('2026-12-21');
    await capture(page, 'record-legal-marks-hold', { fullPage: false });
    await hold.getByRole('button', { name: 'Hold composition' }).click();
    await expect(page.getByText('The CDR holds the composition from the person.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Record an objection' }).click();
    await page.getByRole('button', { name: 'Record objection' }).click();
    await expect(page.getByText('The CDR recorded the objection.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Release…' }).click();
    await page.getByRole('button', { name: 'Release composition' }).click();
    await expect(page.getByText('The CDR released the composition to the person.')).toBeVisible();
});

test('a restricted record, which the patient list leaves out, opens its legal marks', async ({ page }) => {
    // The invented CDR lists no such record, as a CDR lists none under a restriction of processing.
    await page.goto('/patients/0f1e2d3c-4b5a-4968-8776-655443322110/legal-marks');
    await expect(page.getByRole('heading', { name: 'Record not in the patient list' })).toBeVisible();
    await expect(page.getByText('Accuracy contested by the person')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Place a restriction' })).toBeVisible();
    await capture(page, 'record-legal-marks-unlisted');
});
