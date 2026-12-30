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
    // A condition without a value holds the run back and says so.
    await expect(page.getByText('Fill in a value, or remove the condition.')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Run', exact: true })).toBeDisabled();
    await page.getByRole('textbox', { name: 'Value', exact: true }).fill('120');
    await expect(
        page.getByText('AND (o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1'),
    ).toBeVisible();
    await expect(page.getByText(/^Valid AQL 1\.2\./)).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: '131 mm[Hg]', exact: true })).toBeVisible();
    await expect(page.getByRole('cell', { name: '> 300 mm[Hg]', exact: true })).toBeVisible();
    await expect(page.getByRole('cell', { name: '126 mm[Hg] (mean)', exact: true })).toBeVisible();
    await expect(page.getByRole('columnheader', { name: 'systolic_unit' })).toHaveCount(0);
    await expect(page.getByText('the query carries its own LIMIT')).toBeVisible();
    await capture(page, 'query-build');
    await page.getByRole('radio', { name: 'Chart', exact: true }).click();
    await expect(page.getByText(/^5 rows over time\. 1 value of an interval/)).toBeVisible();
    await expect(page.locator('[data-slot="chart-bound"][data-bound="over"] .recharts-line-dot')).toHaveCount(1);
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
    await expect(
        page.getByText(/>= \$v1 OR .*\) AND \(\(.* >= \$v2 OR .*\) OR \(.* >= \$v3 OR .*\)\)\)/),
    ).toBeVisible();
    await expect(page.getByText(/^Valid AQL 1\.2\./)).toBeVisible();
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

test('a query about everyone says whose an entry is, and a point of several units asks for one', async ({ page }) => {
    await page.goto('/queries/build?template=Example+vital+signs.v1');
    const written = page.getByRole('region', { name: 'AQL', exact: true });
    await expect(written).toContainText('o/subject_is_self = true');
    await expect(page.getByText(/is not offered: DV_PROPORTION\./)).toBeVisible();
    await page.getByRole('radio', { name: 'Everyone' }).click();
    await expect(written).toContainText('o/subject_is_self AS about_patient');
    await page.getByRole('button', { name: 'Add a condition' }).click();
    await page.getByRole('combobox', { name: 'Data point' }).nth(1).click();
    await page.getByRole('option', { name: /^Weight/ }).click();
    await page.getByRole('textbox', { name: 'Value', exact: true }).fill('70');
    await expect(page.getByText('Give the unit.', { exact: false })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Run', exact: true })).toBeDisabled();
    await capture(page, 'query-build-unfinished');
    await page.getByRole('combobox', { name: 'Unit' }).click();
    await page.getByRole('option', { name: 'kg', exact: true }).click();
    await expect(page.getByText(/^Valid AQL 1\.2\./)).toBeVisible();
});
