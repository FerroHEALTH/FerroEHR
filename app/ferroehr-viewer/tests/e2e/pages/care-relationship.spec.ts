// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

const CARE = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care';
const RELATIONSHIP = `${CARE}/1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7`;

test('a care relationship opens from the list and is ended', async ({ page }) => {
    await page.goto(CARE);
    await page.locator(`a[href="${RELATIONSHIP}"]`).click();
    await expect(page.getByRole('link', { name: 'All care relationships' })).toBeVisible();
    await expect(page.getByText('Attending physician')).toBeVisible();
    await expect(page.getByText('example-hospital', { exact: false })).toBeVisible();
    await capture(page, 'record-care-one');
    await page.getByRole('button', { name: 'End…' }).click();
    const dialog = page.getByRole('alertdialog', { name: 'End this care relationship?' });
    await expect(dialog).toBeVisible();
    await capture(page, 'record-care-end', { fullPage: false });
    await dialog.getByRole('button', { name: 'End relationship' }).click();
    await expect(page.getByText('The care relationship has ended.')).toBeVisible();
});

test('the role and the period of a care relationship are changed', async ({ page }) => {
    await page.goto(RELATIONSHIP);
    await page.getByRole('button', { name: 'Change…' }).click();
    const sheet = page.getByRole('dialog', { name: 'Change the care relationship' });
    await expect(sheet.getByRole('combobox', { name: 'Care role' })).toContainText('ATND');
    await expect(sheet.getByRole('button', { name: 'Save' })).toBeDisabled();
    await sheet.getByLabel('Until').fill('2026-12-01');
    await sheet.getByRole('button', { name: 'Save' }).click();
    await expect(sheet.getByText('The last day is before the first.')).toBeVisible();
    await sheet.getByLabel('Until').fill('2027-01-31');
    await expect(sheet.getByText('The last day is before the first.')).toBeHidden();
    await capture(page, 'record-care-change', { fullPage: false });
    await sheet.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('The CDR saved the care relationship.')).toBeVisible();
    await expect(sheet).toHaveCount(0);
});

test('a care relationship written by mistake is removed', async ({ page }) => {
    await page.goto(RELATIONSHIP);
    await page.getByRole('button', { name: 'Remove…' }).click();
    const dialog = page.getByRole('alertdialog', { name: 'Remove this care relationship?' });
    await dialog.getByRole('button', { name: 'Remove relationship' }).click();
    await expect(page).toHaveURL(new RegExp(`${CARE}$`));
    await expect(page.getByText('The CDR removed the care relationship.')).toBeVisible();
});
