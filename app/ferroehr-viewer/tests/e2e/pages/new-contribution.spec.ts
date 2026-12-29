// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('several changes are committed as one contribution', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions');
    await page.getByRole('link', { name: 'Commit several changes' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'New composition' }).click();
    await page.getByRole('combobox', { name: 'Template' }).click();
    await page.getByRole('option').first().click();
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await page.getByRole('option', { name: 'Secondary medical care' }).click();
    await page.getByRole('button', { name: 'Body temperature', exact: true }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await capture(page, 'record-contribution-stage');
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'EHR status' }).click();
    await expect(page.getByText('A change is open and not staged.', { exact: false })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Commit 1 change' })).toBeDisabled();
    await page.getByRole('switch', { name: 'Queryable' }).click();
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'New version of a composition' }).click();
    await page.getByRole('combobox', { name: 'Composition' }).click();
    await page
        .getByRole('option', { name: /^Vital signs/ })
        .first()
        .click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('999');
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page
        .getByRole('textbox', { name: 'Description' })
        .fill('Night shift handover: note, corrected reading, status checked.');
    await capture(page, 'record-contribution-new');
    await page.getByRole('button', { name: 'Commit 3 changes' }).click();
    await expect(page.getByText(/A newer version of one of these was saved/)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Commit 3 changes' })).toBeVisible();
    await capture(page, 'record-contribution-stale');
    await page.getByRole('button', { name: /^Edit Vital signs/ }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.9');
    await page.getByRole('button', { name: 'Update this change' }).click();
    await page.getByRole('button', { name: 'Commit 3 changes' }).click();
    await expect(page.getByText('The CDR committed every change as one contribution.')).toBeVisible();
});

test('a refused contribution names the change it was refused for and keeps the others', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions/new');
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'EHR status' }).click();
    await page.getByRole('switch', { name: 'Queryable' }).click();
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'New version of a composition' }).click();
    await page.getByRole('combobox', { name: 'Composition' }).click();
    await page
        .getByRole('option', { name: /^Vital signs/ })
        .first()
        .click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('998');
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('textbox', { name: 'Description' }).fill('Corrected reading.');
    await page.getByRole('button', { name: 'Commit 2 changes' }).click();
    await expect(page.getByText('The CDR refused one of the changes, so it committed none of them.')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Commit 2 changes' })).toBeVisible();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('998');
    // The page leads to the refused temperature, beside the unit the template does not allow.
    await expect(
        page.getByText(/^The CDR refuses this change\. What is not allowed stands at: Body temperature › /),
    ).toBeVisible();
    await capture(page, 'record-contribution-refused');
});
