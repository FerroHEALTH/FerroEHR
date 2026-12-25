// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

test('the registers of the access policy', async ({ page }) => {
    await page.goto('/access-policy/registers');
    await expect(page.getByRole('heading', { level: 1, name: 'Registers' })).toBeVisible();
    await expect(page.getByText('Professionals')).toBeVisible();
    await expect(page.getByText('4,210')).toBeVisible();
    await expect(page.getByText('Parties of kind Group').filter({ visible: true })).toBeVisible();
    await capture(page, 'registers');
});

test('the roles that hold a grant', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await expect(page.getByRole('heading', { level: 1, name: 'Roles and grants' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Ward 4 nurse' }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Dr Alex Mock').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Ended').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'grants');
});

test('the system agents', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('radio', { name: /System agents/ }).click();
    await expect(page.getByText('svc-lab-interface').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('City Lab').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'grants-agents');
});

test('a role with its grants and its performer', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('link', { name: 'Ward 4 nurse' }).filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4 nurse' })).toBeVisible();
    await expect(page.getByText('scope=ward4').first()).toBeVisible();
    await expect(page.getByText('Ward 4 nursing team')).toBeVisible();
    await expect(page.getByText('Records office', { exact: false })).toBeVisible();
    await capture(page, 'role');
});

test('a role is given to a party with its days and reason', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('button', { name: 'Give a grant' }).click();
    const dialog = page.getByRole('dialog', { name: 'Give a grant' });
    await expect(dialog).toBeVisible();
    await dialog.getByRole('searchbox').fill('Lee');
    await dialog.getByRole('searchbox').press('Enter');
    await dialog.getByRole('button', { name: 'Lee Sample · Person' }).click();
    await dialog.getByRole('combobox', { name: 'Role' }).click();
    await choose(page.getByRole('option', { name: 'Attending physician' }));
    await dialog.getByLabel('From').fill('2027-01-01');
    await dialog.getByLabel('Reason').fill('Joins Ward 4 from 1 January.');
    await capture(page, 'give-grant', { fullPage: false });
    await dialog.getByRole('button', { name: 'Give grant', exact: true }).click();
    await expect(page.getByText('The CDR gave the role.')).toBeVisible();
});
