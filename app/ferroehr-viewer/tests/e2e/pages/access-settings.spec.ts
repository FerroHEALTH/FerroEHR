// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the access settings of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Access', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Mental health notes hidden' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Restriction on mental health notes' })).toBeVisible();
    await capture(page, 'record-access');
});

test('new access settings are committed with a note', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access');
    await page.getByRole('link', { name: 'Edit settings' }).click();
    await expect(page.getByRole('heading', { name: 'Commit new access settings' })).toBeVisible();
    await page.getByRole('button', { name: 'Remove directive 2' }).click();
    await page.getByRole('button', { name: 'Add a directive' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a directive' });
    await dialog.getByLabel('Name', { exact: true }).fill('Share everything with the GP');
    await dialog.getByRole('button', { name: 'Add', exact: true }).click();
    await page.getByLabel('Note').fill('Patient asked on the phone to share everything with the GP.');
    await capture(page, 'record-access-edit');
    await page.getByRole('button', { name: 'Commit version 3' }).click();
    const check = page.getByRole('alertdialog', { name: 'Check what changes' });
    await expect(check.getByText(/^Everyone but the person: may see the whole record/)).toBeVisible();
    await expect(check.getByText('This directive no longer applies.')).toBeVisible();
    await check.getByRole('button', { name: 'Commit', exact: true }).click();
    await expect(page.getByText('The CDR saved the new version of the access settings.')).toBeVisible();
});

test('a kind of document is hidden from everyone except one party', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access/edit');
    await page.getByRole('button', { name: 'Add a directive' }).click();
    const sheet = page.getByRole('dialog', { name: 'Add a directive' });
    await sheet.getByLabel('Name', { exact: true }).fill('Vital signs hidden, except from the GP');
    await sheet.getByRole('combobox', { name: 'Kind' }).click();
    await page.getByRole('option', { name: 'Restriction' }).click();
    await sheet.getByRole('combobox', { name: 'Covers' }).click();
    await page.getByRole('option', { name: 'Kinds of document' }).click();
    await expect(sheet.getByRole('button', { name: 'Add', exact: true })).toBeDisabled();
    await sheet.getByRole('checkbox', { name: /^Example vital signs/ }).click();
    await expect(sheet.getByText('3 that this covers now')).toBeVisible();
    await sheet.getByRole('searchbox', { name: 'Except' }).fill('Pat');
    await sheet.getByRole('searchbox', { name: 'Except' }).press('Enter');
    await sheet.getByRole('list', { name: 'Except' }).getByRole('button').first().click();
    await capture(page, 'record-access-directive', { fullPage: false });
    await sheet.getByRole('button', { name: 'Add', exact: true }).click();
    await page.getByLabel('Note').fill('Patient asked to hide the vital signs.');
    await page.getByRole('button', { name: 'Commit version 3' }).click();
    const check = page.getByRole('alertdialog', { name: 'Check what changes' });
    await expect(
        check.getByText(/^Every health professional: no longer sees every document of these kinds/),
    ).toBeVisible();
    await expect(check.getByText(/^This does not apply to /)).toBeVisible();
    await expect(check.getByText(/^In an emergency, /)).toBeVisible();
    await expect(check.getByText('Tell the person: hiding data can affect the care they get.')).toBeVisible();
    await capture(page, 'record-access-check', { fullPage: false });
    await check.getByRole('button', { name: 'Commit', exact: true }).click();
    await expect(page.getByText('The CDR saved the new version of the access settings.')).toBeVisible();
});

test('a category of data is hidden, with what it covers now', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access/edit');
    await page.getByRole('button', { name: 'Add a directive' }).click();
    const sheet = page.getByRole('dialog', { name: 'Add a directive' });
    await sheet.getByLabel('Name', { exact: true }).fill('Test results hidden');
    await sheet.getByRole('combobox', { name: 'Kind' }).click();
    await page.getByRole('option', { name: 'Restriction' }).click();
    await sheet.getByRole('combobox', { name: 'Covers' }).click();
    await page.getByRole('option', { name: 'Data the access policy marks' }).click();
    await expect(sheet.getByRole('checkbox', { name: /^Mental health/ })).toBeVisible();
    await expect(sheet.getByText('1 that this covers now')).toBeVisible();
    await sheet.getByRole('combobox', { name: 'Covers' }).click();
    await page.getByRole('option', { name: 'Categories of data' }).click();
    await expect(sheet.getByRole('button', { name: 'Add', exact: true })).toBeDisabled();
    await sheet.getByRole('checkbox', { name: /^Laboratory and other test results/ }).click();
    await expect(sheet.getByText('4 that this covers now')).toBeVisible();
    await expect(sheet.getByText('None that this covers now')).toBeVisible();
    await expect(sheet.getByText(/^The CDR puts no kind of document in this category/).first()).toBeVisible();
    await capture(page, 'record-access-category', { fullPage: false });
    await sheet.getByRole('button', { name: 'Add', exact: true }).click();
    await page.getByLabel('Note').fill('Patient asked to hide the test results.');
    await page.getByRole('button', { name: 'Commit version 3' }).click();
    const check = page.getByRole('alertdialog', { name: 'Check what changes' });
    await expect(
        check.getByText(/every document of these categories: Laboratory and other test results \(4 now\)/),
    ).toBeVisible();
    await check.getByRole('button', { name: 'Commit', exact: true }).click();
    await expect(page.getByText('The CDR saved the new version of the access settings.')).toBeVisible();
});
