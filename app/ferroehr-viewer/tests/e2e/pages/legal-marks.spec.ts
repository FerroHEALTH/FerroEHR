// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

/** The invented record under a restriction of processing (`status.cdr.ts`). */
const RESTRICTED_EHR = '5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368';

test('the legal marks of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/legal-marks');
    await expect(page.getByRole('heading', { name: 'Restriction of processing' })).toBeVisible();
    await expect(page.getByText('Accuracy contested by the person')).toBeVisible();
    await expect(page.getByText('Stands', { exact: true })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Laboratory results' })).toBeVisible();
    // A restriction says that a note was recorded and never shows its text.
    await expect(page.getByText('Note recorded', { exact: true }).filter({ visible: true })).toHaveCount(1);
    await expect(page.getByText('Invented note for the test')).toHaveCount(0);
    // The hold that ended offers no release, and its composition is not said to be gone.
    await expect(page.getByText('Ended', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Release…' })).toHaveCount(1);
    await expect(page.getByText('A composition whose name was not read').filter({ visible: true })).toHaveCount(1);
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
    const release = page.getByRole('alertdialog', { name: 'Release the composition to the person' });
    await expect(release.getByText('Laboratory results')).toBeVisible();
    await expect(release.getByText('2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e')).toBeVisible();
    await capture(page, 'record-legal-marks-release', { fullPage: false });
    await release.getByRole('button', { name: 'Release composition' }).click();
    await expect(page.getByText('The CDR released the composition to the person.')).toBeVisible();
});

test('a restricted record, whose patient the CDR does not name, opens its legal marks', async ({ page }) => {
    await page.goto('/patients/0f1e2d3c-4b5a-4968-8776-655443322110/legal-marks');
    await expect(page.getByRole('heading', { name: 'Patient not named' })).toBeVisible();
    await expect(page.getByText('Accuracy contested by the person')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Place a restriction' })).toBeVisible();
    // The CDR refuses the list of compositions, so no hold can be placed and the page says why.
    await expect(page.getByRole('button', { name: 'Hold a composition' })).toHaveCount(0);
    await expect(page.getByText(/^The CDR did not list the compositions \(403\)/)).toBeVisible();
    await capture(page, 'record-legal-marks-unlisted');
});

test('the EHR id of a restricted record finds its legal marks in the patient list', async ({ page }) => {
    await page.goto('/patients');
    const search = page.getByRole('searchbox', { name: 'Name, birth date, subject id or EHR id' });
    await search.fill(RESTRICTED_EHR);
    await search.press('Enter');
    await expect(page).toHaveURL(new RegExp(`/patients/${RESTRICTED_EHR}/legal-marks$`));
    await expect(page.getByRole('heading', { name: 'Patient not named' })).toBeVisible();
});
