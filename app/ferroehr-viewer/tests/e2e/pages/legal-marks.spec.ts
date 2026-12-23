// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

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
    await page.getByRole('option', { name: /^Admission note/ }).click();
    await expect(page.getByRole('listbox')).toBeHidden();
    await restrict.getByLabel('Ground').click();
    await page.getByRole('option', { name: 'Accuracy contested by the person' }).click();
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
    await page.getByRole('option', { name: /^Laboratory results/ }).click();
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

/** The record each screen holds from disposal: the screens run side by side over one CDR. */
const HELD: Record<string, string> = {
    desktop: 'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177',
    'desktop-dark': '0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034',
    phone: 'f61a7d09-8e2b-4a3c-9d4f-1b6c0e8a5520',
};

test('a record held from disposal, and the hold lifted', async ({ page }, info) => {
    await page.goto(`/patients/${HELD[info.project.name]}/legal-marks`);
    await page.getByRole('button', { name: 'Hold from disposal' }).click();
    const hold = page.getByRole('alertdialog', { name: 'Hold this record from disposal' });
    await expect(hold.getByLabel('Jurisdiction')).toHaveCount(0);
    await hold.getByRole('button', { name: 'Place hold' }).click();
    await expect(hold.getByText('Say why the record is held, in at most 500 characters.')).toBeVisible();
    await hold.getByLabel('Ground').fill('Legal claim pending');
    await capture(page, 'record-legal-marks-disposal', { fullPage: false });
    await hold.getByRole('button', { name: 'Place hold' }).click();
    await expect(page.getByText('The CDR holds the record from disposal.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await expect(page.getByText(/Legal claim pending$/)).toBeVisible();
    // The hold keeps the jurisdiction and the anchor.
    await expect(page.getByText('NL', { exact: true })).toBeVisible();
    await capture(page, 'record-legal-marks-disposal-held');
    await page.getByRole('button', { name: 'Lift the hold' }).click();
    await page.getByRole('button', { name: 'Lift hold' }).click();
    await expect(page.getByText('The CDR lifted the hold from disposal.')).toBeVisible();
    await expect(page.getByText(/Legal claim pending$/)).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Hold from disposal' })).toBeVisible();
});

test('a hold of a record with no jurisdiction asks for one', async ({ page }) => {
    await page.goto('/patients/5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368/legal-marks');
    await page.getByRole('button', { name: 'Hold from disposal' }).click();
    const hold = page.getByRole('alertdialog', { name: 'Hold this record from disposal' });
    await expect(hold.getByLabel('Jurisdiction')).toBeVisible();
    await hold.getByLabel('Jurisdiction').fill('');
    await hold.getByLabel('Ground').fill('Legal claim pending');
    await hold.getByRole('button', { name: 'Place hold' }).click();
    await expect(hold.getByText('Name the jurisdiction the retention rules go by.')).toBeVisible();
    await capture(page, 'record-legal-marks-disposal-jurisdiction', { fullPage: false });
});
