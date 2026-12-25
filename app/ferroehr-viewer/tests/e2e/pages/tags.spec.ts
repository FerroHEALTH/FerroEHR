// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

test('the tags of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Tags', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'research-consent' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'EHR status v3' })).toBeVisible();
    await capture(page, 'record-tags');
    await page.getByPlaceholder('Filter by key or value').fill('lab');
    await expect(page.getByRole('cell', { name: 'source' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'review' })).toHaveCount(0);
    await capture(page, 'record-tags-filtered');
});

test('a tag is set on a composition from the dialog', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/tags');
    await page.getByRole('button', { name: 'Set a tag' }).click();
    const dialog = page.getByRole('dialog', { name: 'Set a tag' });
    await expect(dialog).toBeVisible();
    await dialog.getByLabel('Key', { exact: true }).fill('follow-up');
    await dialog.getByLabel('Value', { exact: true }).fill('cardiology');
    await capture(page, 'record-tags-set', { fullPage: false });
    await page.getByRole('button', { name: 'Set tag', exact: true }).click();
    await expect(page.getByText('The CDR set the tag.')).toBeVisible();
    await capture(page, 'record-tags-saved', { fullPage: false });
});

test('a tag is removed after its removal is confirmed', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/tags');
    await page.getByRole('button', { name: 'Row actions' }).first().click();
    await choose(page.getByRole('menuitem', { name: 'Remove tag' }));
    await expect(page.getByRole('alertdialog', { name: 'Remove the tag review?' })).toBeVisible();
    await capture(page, 'record-tags-remove', { fullPage: false });
    await page.getByRole('button', { name: 'Remove', exact: true }).click();
    await expect(page.getByText('The CDR removed the tag.')).toBeVisible();
});
