// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

test('the template list', async ({ page }, info) => {
    await page.goto('/templates');
    await expect(page.getByRole('heading', { level: 1, name: 'Templates' })).toBeVisible();
    await expect(page.getByText('Example vital signs.v1')).toBeVisible();
    if (info.project.name !== 'phone')
        await expect(page.getByRole('columnheader')).toContainText([
            'Template id',
            'Concept',
            'ADL',
            'Archetypes',
            'Compositions',
            'Uploaded',
        ]);
    await capture(page, 'templates');
});

test('the template list narrowed to ADL 2', async ({ page }) => {
    await page.goto('/templates?adl=2');
    await expect(page.getByText('openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0')).toBeVisible();
    await expect(page.getByText('Example vital signs.v1')).toHaveCount(0);
});

test("a template's tree", async ({ page }) => {
    await page.goto('/templates');
    await page.getByRole('link', { name: 'Example vital signs.v1' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Example vital signs.v1' })).toBeVisible();
    await page.getByRole('treeitem', { name: /Systolic/ }).click();
    await expect(page.getByText('0 to 1000 mm[Hg]')).toBeVisible();
    await capture(page, 'template');
});

test("a template's web template", async ({ page }) => {
    await page.goto('/templates/Example%20vital%20signs.v1/web');
    await expect(page.getByRole('cell', { name: 'example_vital_signs/blood_pressure/position' })).toBeVisible();
    await expect(page.getByText('4 codes').filter({ visible: true })).toBeVisible();
    await capture(page, 'template-web');
});

test("a template's source", async ({ page }) => {
    await page.goto('/templates/Example%20vital%20signs.v1/source');
    await expect(page.getByRole('radio', { name: 'OPT (XML)' })).toBeChecked();
    await expect(page.getByText('<concept>Vital signs</concept>')).toBeVisible();
    await capture(page, 'template-source');
});

test("a template's example is downloaded and the template deleted after its id is typed", async ({ page }) => {
    await page.goto('/templates/Example%20vital%20signs.v1');
    const more = page.getByRole('button', { name: 'More actions' });
    await more.click();
    const download = page.waitForEvent('download');
    await choose(page.getByRole('menuitem', { name: 'Download an example composition' }));
    expect((await download).suggestedFilename()).toBe('Example_vital_signs.v1.example.json');
    await more.click();
    await choose(page.getByRole('menuitem', { name: 'Delete template…' }));
    const dialog = page.getByRole('alertdialog', { name: 'Delete Example vital signs.v1?' });
    await dialog.getByRole('textbox').fill('Example vital signs.v1');
    await capture(page, 'delete-template', { fullPage: false });
    await dialog.getByRole('button', { name: 'Delete template', exact: true }).click();
    await expect(page.getByText('The CDR deleted the template.')).toBeVisible();
});

test("a template's compositions", async ({ page }, info) => {
    await page.goto('/templates/Example%20vital%20signs.v1');
    await page.getByRole('link', { name: 'Compositions', exact: true }).click();
    await expect(page.getByText('41,220 compositions, 2,914 today')).toBeVisible();
    await expect(page.getByRole('link', { name: /Robin Example/ })).toBeVisible();
    if (info.project.name !== 'phone')
        await expect(page.getByRole('columnheader')).toContainText([
            'Patient',
            'Composition',
            'Start',
            'Composer',
            'Version',
        ]);
    await capture(page, 'template-compositions');
    await page.getByPlaceholder('Search by patient').fill('Jordan');
    await page.getByPlaceholder('Search by patient').press('Enter');
    await expect(page).toHaveURL(/\/templates\/Example%20vital%20signs\.v1\/compositions$/);
});
