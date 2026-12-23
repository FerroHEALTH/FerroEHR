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
    await page.getByRole('radio', { name: 'Chart', exact: true }).click();
    await expect(page.getByText(/^6 rows over time/)).toBeVisible();
    await capture(page, 'query-chart');
});

test('a group of conditions is written in brackets, and the query opens in AQL and back', async ({ page }) => {
    await page.goto('/queries/build?template=Example+vital+signs.v1');
    const add = page.getByRole('button', { name: 'Add a condition' });
    const values = page.getByRole('textbox', { name: 'Value', exact: true });
    await add.click();
    await values.fill('140');
    await page.getByRole('button', { name: 'Add a group' }).click();
    // The group stands between the query's own conditions and its button to add one more.
    await add.first().click();
    await values.nth(1).fill('90');
    await values.nth(2).fill('100');
    await expect(page.getByText(/>= \$v1 AND \(.* >= \$v2 OR .* >= \$v3\)\)/)).toBeVisible();
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
    await capture(page, 'query-build-group');
    await page.getByRole('button', { name: 'Open in AQL' }).click();
    await expect(page).toHaveURL(/\/queries\/aql$/);
    const back = page.getByRole('button', { name: 'Open in Build' });
    await expect(back).toBeEnabled();
    const editor = page.getByRole('textbox', { name: 'AQL', exact: true });
    const written = await editor.inputValue();
    await editor.fill(`${written}\n`);
    await expect(back).toBeDisabled();
    await expect(page.getByText('You changed the AQL, so Build no longer has a form for it.')).toBeVisible();
    await editor.fill(written);
    await back.click();
    await expect(page.getByRole('heading', { level: 1, name: 'Build' })).toBeVisible();
    await expect(values.nth(2)).toHaveValue('100');
});
