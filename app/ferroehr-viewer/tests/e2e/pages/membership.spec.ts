// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

const WARD = '/parties/1f00aa00-0000-4000-8000-000000000002/relationships';
const PHYSICIAN = '/parties/1f00aa00-0000-4000-8000-000000000003/relationships';
const MEMBERSHIP = '/memberships/6f00ff00-0000-4000-8000-000000000001';

test('a person is made a member of a ward, and the dialog says what follows', async ({ page }) => {
    await page.goto(WARD);
    await page.getByRole('button', { name: 'Add a membership' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a membership' });
    await dialog.getByRole('button', { name: 'Add membership' }).click();
    await expect(dialog.getByText('Choose a person and a care team or unit.')).toBeVisible();
    await dialog.getByRole('searchbox', { name: 'Member' }).fill('Pat');
    await dialog.getByRole('searchbox', { name: 'Member' }).press('Enter');
    await dialog.getByRole('button', { name: 'Dr Pat Example · Person' }).click();
    await dialog.getByRole('combobox', { name: 'Role in the team' }).click();
    await choose(page.getByRole('option', { name: /ATND$/ }));
    await dialog.getByLabel('From', { exact: true }).fill('2026-12-23');
    await dialog.getByLabel('Until', { exact: true }).fill('2026-12-01');
    await dialog.getByRole('button', { name: 'Add membership' }).click();
    await expect(dialog.getByText('The last day is before the first.')).toBeVisible();
    await dialog.getByLabel('Until', { exact: true }).fill('2027-01-31');
    await expect(
        dialog.getByText(
            /^From .*2026 until .*2027, Dr Pat Example may open the records of the patients in the care of Ward 4\.$/,
        ),
    ).toBeVisible();
    await capture(page, 'membership-add', { fullPage: false });
    await dialog.getByRole('button', { name: 'Add membership' }).click();
    await expect(page.getByText('The CDR stored the membership.')).toBeVisible();
});

test("a person's page asks for the team", async ({ page }) => {
    await page.goto(PHYSICIAN);
    await page.getByRole('button', { name: 'Add a membership' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a membership' });
    await dialog.getByRole('searchbox', { name: 'Team or unit' }).fill('Ward');
    await dialog.getByRole('searchbox', { name: 'Team or unit' }).press('Enter');
    await expect(dialog.getByRole('button', { name: /^Ward 4 · Group/ })).toBeVisible();
});

test('a membership opens from the ward and its period is changed', async ({ page }) => {
    await page.goto(WARD);
    await page.locator(`a[href="${MEMBERSHIP}"]`).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Dr Pat Example in Ward 4' })).toBeVisible();
    await expect(page.getByText('Attending physician')).toBeVisible();
    await capture(page, 'membership');
    await page.getByRole('button', { name: 'Change…' }).click();
    const sheet = page.getByRole('dialog', { name: 'Change the membership' });
    await expect(sheet.getByRole('combobox', { name: 'Role in the team' })).toContainText('ATND');
    await expect(sheet.getByRole('button', { name: 'Save' })).toBeDisabled();
    await sheet.getByLabel('Until', { exact: true }).fill('2027-01-31');
    await expect(sheet.getByText('What this does')).toBeVisible();
    await capture(page, 'membership-change', { fullPage: false });
    await sheet.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('The CDR saved the membership.')).toBeVisible();
    await expect(sheet).toHaveCount(0);
});

test('a membership is ended after the page says what the person can no longer open', async ({ page }) => {
    await page.goto(MEMBERSHIP);
    await page.getByRole('button', { name: 'End…' }).click();
    const dialog = page.getByRole('alertdialog', { name: 'End this membership?' });
    await expect(dialog.getByText(/Dr Pat Example can no longer open the records/)).toBeVisible();
    await capture(page, 'membership-end', { fullPage: false });
    await dialog.getByRole('button', { name: 'End membership' }).click();
    await expect(page.getByText('The membership has ended.')).toBeVisible();
});

test('a membership the identity provider keeps is shown with its owner and not changed', async ({ page }) => {
    await page.goto('/memberships/6f00ff00-0000-4000-8000-000000000009');
    await expect(page.getByText('The identity provider', { exact: true })).toBeVisible();
    await expect(page.getByText(/^The identity provider keeps this membership\./)).toBeVisible();
    await expect(page.getByText('No first or last day')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Change…' })).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'End…' })).toHaveCount(0);
    await capture(page, 'membership-provisioned');
});
