// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

test('adding a relationship to a party', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002/relationships');
    await page.getByRole('button', { name: 'Add a relationship' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a relationship' });
    await dialog.getByRole('searchbox', { name: 'Other party' }).fill('Pat');
    await dialog.getByRole('searchbox', { name: 'Other party' }).press('Enter');
    await dialog.getByRole('button', { name: 'Dr Pat Example · Person' }).click();
    await dialog.getByLabel('Relationship', { exact: true }).fill('Employed by');
    await dialog.getByRole('combobox', { name: 'Direction' }).click();
    await choose(page.getByRole('option', { name: 'Incoming: from Dr Pat Example to Ward 4' }));
    await dialog.getByLabel('From', { exact: true }).fill('2026-12-18');
    await capture(page, 'party-relationship', { fullPage: false });
    await dialog.getByRole('button', { name: 'Add relationship' }).click();
    await expect(page.getByText('The CDR stored the relationship.')).toBeVisible();
});

test('a membership is not added as a plain relationship, and the dialog says why', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002/relationships');
    await page.getByRole('button', { name: 'Add a relationship' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a relationship' });
    await dialog.getByRole('searchbox', { name: 'Other party' }).fill('Pat');
    await dialog.getByRole('searchbox', { name: 'Other party' }).press('Enter');
    await dialog.getByRole('button', { name: 'Dr Pat Example · Person' }).click();
    await dialog.getByLabel('Relationship', { exact: true }).fill('member');
    await dialog.getByRole('button', { name: 'Add relationship' }).click();
    await expect(dialog.getByText(/^A membership decides who may open records/)).toBeVisible();
    await expect(dialog.getByLabel('Relationship', { exact: true })).toHaveValue('member');
    await capture(page, 'party-relationship-refused', { fullPage: false });
});
