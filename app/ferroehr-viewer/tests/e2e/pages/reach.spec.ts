// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

const EHR = '7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';

test.use({ storageState: { cookies: [], origins: [] } });

/** Signs in with the CDR account `user`. */
async function signIn(page: Page, user: string) {
    await page.goto('/sign-in');
    await page.getByLabel('Username').fill(user);
    await page.getByLabel('Password').fill('synthetic-password');
    await page.getByRole('button', { name: /Sign in/ }).click();
    await expect(page).toHaveURL(/\/$/);
}

test('a clinician is offered no page that is an administrator’s', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone holds the sidebar in its menu sheet');
    await signIn(page, 'synthetic-clinician');
    const sidebar = page.locator('[data-slot=sidebar]');
    await expect(sidebar.getByRole('link', { name: 'Patients' })).toBeVisible();
    for (const name of ['Audit trail', 'Access log', 'Retention']) {
        await expect(sidebar.getByRole('link', { name, exact: true })).toHaveCount(0);
    }
});

test('a clinician opens a record by its EHR id', async ({ page }) => {
    await signIn(page, 'synthetic-clinician');
    await page.goto('/patients');
    await expect(page.getByText('Open a record by its EHR id.')).toBeVisible();
    await capture(page, 'patients-by-id');
    await page.getByLabel('EHR id').fill('Sample');
    await page.getByRole('button', { name: 'Open record' }).click();
    await expect(page.getByText('This is no EHR id.')).toBeVisible();
    await page.getByLabel('EHR id').fill(EHR);
    await page.getByRole('button', { name: 'Open record' }).click();
    await expect(page).toHaveURL(new RegExp(`/patients/${EHR}$`));
    const tabs = page.getByRole('navigation', { name: 'Views of this record' });
    await expect(tabs.getByRole('link', { name: 'Status' })).toBeVisible();
    await expect(tabs.getByRole('link', { name: 'Access', exact: true })).toBeVisible();
    await expect(tabs.getByRole('link', { name: 'Legal marks' })).toHaveCount(0);
    await expect(tabs.getByRole('link', { name: 'Access log' })).toHaveCount(0);
});

test('a page of the administrator says so on every record', async ({ page }) => {
    await signIn(page, 'synthetic-clinician');
    await page.goto(`/patients/${EHR}/legal-marks`);
    await expect(page.getByText('The administrator reads this')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Place a restriction' })).toHaveCount(0);
    await capture(page, 'legal-marks-administrator');
});

test('a form says which template the policy keeps from the user', async ({ page }) => {
    await signIn(page, 'synthetic-clinician');
    await page.goto(`/patients/${EHR}/compositions/new`);
    await expect(
        page.getByText('The access policy does not let your role write: Example medication list.v1.'),
    ).toBeVisible();
    await page.getByRole('combobox', { name: 'Template' }).click();
    await expect(page.getByRole('option', { name: 'Example vital signs.v1' })).toBeVisible();
    await expect(page.getByRole('option', { name: 'Example medication list.v1' })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await capture(page, 'composition-barred');
});

test('a user who reads no record is told so on the first page', async ({ page }) => {
    await signIn(page, 'synthetic-visitor');
    await expect(page.getByText('This account reads no records')).toBeVisible();
    await capture(page, 'no-records');
});
