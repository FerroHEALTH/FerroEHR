// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access policy', async ({ page }) => {
    await page.goto('/access-policy');
    await expect(page.getByRole('heading', { level: 1, name: 'Access policy' })).toBeVisible();
    await expect(page.getByText('Mental health notes')).toBeVisible();
    await expect(page.getByText('The access log keeps each entry for 5 years.')).toBeVisible();
    await capture(page, 'access-policy');
});

test('the versions of the access policy', async ({ page }) => {
    await page.goto('/access-policy');
    await page.getByRole('link', { name: 'Versions' }).filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Access policy versions' })).toBeVisible();
    await expect(page.getByText('What version 2 changed')).toBeVisible();
    await expect(page.getByText('Classification: Mental health notes')).toBeVisible();
    await capture(page, 'access-policy-versions');
});

test('a past version of the access policy', async ({ page }) => {
    await page.goto('/access-policy/versions');
    await page.getByRole('link', { name: 'Version 1' }).filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Access policy, version 1' })).toBeVisible();
    await expect(page.getByText('A past version, as it was committed.', { exact: false })).toBeVisible();
    await expect(page.getByText('A clinical access may leave it out').filter({ visible: true })).toBeVisible();
    await expect(
        page
            .getByText('role nurse and organisation type emergency department', { exact: false })
            .filter({ visible: true }),
    ).toBeVisible();
    await expect(
        page.getByText('Caseload, Data shared across episodes, Conflict of interest', { exact: false }),
    ).toBeVisible();
    await capture(page, 'access-policy-version');
});

test('an access policy edit is reviewed and committed', async ({ page }) => {
    await page.goto('/access-policy');
    await page.getByRole('link', { name: 'Edit policy' }).filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Edit the access policy' })).toBeVisible();
    await page.getByRole('switch', { name: 'Require a care relationship' }).click();
    await page.getByRole('button', { name: 'Add a rule' }).click();
    const sheet = page.getByRole('dialog', { name: 'Add a rule' });
    await sheet.getByRole('textbox', { name: 'Name' }).fill('No export of mental health notes');
    await sheet.getByRole('checkbox', { name: 'Export' }).click();
    await sheet.getByRole('textbox', { name: 'Archetype' }).fill('openEHR-EHR-COMPOSITION.mental_health_note.v1');
    await capture(page, 'access-policy-rule', { fullPage: false });
    await sheet.getByRole('button', { name: 'Add', exact: true }).click();
    await expect(sheet).toBeHidden();
    await capture(page, 'access-policy-edit');
    await page.getByRole('button', { name: 'Review the change' }).click();
    const review = page.getByRole('dialog', { name: 'Version 3 of the access policy' });
    await expect(review.getByText('Rule: No export of mental health notes')).toBeVisible();
    await capture(page, 'access-policy-review', { fullPage: false });
    await review.getByRole('button', { name: 'Commit version 3' }).click();
    await expect(page.getByText('The CDR committed the new version of the access policy.')).toBeVisible();
});
