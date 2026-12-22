// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('a query is built from a template and runs', async ({ page }) => {
    await page.goto('/queries/build');
    await page.getByRole('combobox', { name: 'Template' }).click();
    await page.getByRole('option', { name: 'Example vital signs.v1' }).click();
    await expect(page.getByRole('radio', { name: /Data points/ })).toBeChecked();
    await page.getByRole('combobox', { name: 'Data point' }).first().click();
    await page.getByRole('option', { name: /^Systolic/ }).click();
    await page.getByRole('button', { name: 'Add a condition' }).click();
    await page.getByRole('combobox', { name: 'Data point' }).nth(1).click();
    await page.getByRole('option', { name: /^Systolic/ }).click();
    await page.getByRole('textbox', { name: 'Value', exact: true }).fill('120');
    await expect(
        page.getByText('AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1'),
    ).toBeVisible();
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: '131' })).toBeVisible();
    await capture(page, 'query-build');
});
