// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

/** The invented code system of the terminology server. */
const FINDINGS = 'http://example.org/fhir/CodeSystem/findings';

/** Names the invented code system, which the list does not offer. */
async function chooseFindings(page: Page) {
    await page.getByRole('combobox', { name: 'Code system' }).click();
    await pick(page.getByRole('option', { name: 'Another one' }));
    await page.getByLabel('URL of the code system').fill(FINDINGS);
}

test('looking a text up and opening one of its concepts', async ({ page }) => {
    await page.goto('/terminology');
    await chooseFindings(page);
    await page.getByLabel('Code or text').fill('lung');
    await page.getByRole('button', { name: 'Look up' }).click();
    await expect(page.getByText('11 concepts')).toBeVisible();
    await expect(page.getByText('Inactive').filter({ visible: true })).toBeVisible();
    await page.getByRole('link', { name: 'F100', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'F100 Inflammation of the lung' })).toBeVisible();
    await expect(page.getByText('longontsteking')).toBeVisible();
    await expect(page.getByText('11 concepts')).toBeVisible();
    await capture(page, 'terminology');
});

test('a code opens its concept without a search result', async ({ page }) => {
    await page.goto(`/terminology?${new URLSearchParams({ system: FINDINGS, q: 'F10' }).toString()}`);
    await expect(page.getByRole('heading', { level: 2, name: 'F10 Disorder of the respiratory system' })).toBeVisible();
    await expect(page.getByText('No concept matches.')).toBeVisible();
});

test('walking the hierarchy and testing one code under another', async ({ page }) => {
    await page.goto(`/terminology/hierarchy?${new URLSearchParams({ system: FINDINGS, code: 'F10' }).toString()}`);
    await page.getByRole('link', { name: /^F100 / }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Around F100' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'F10 Disorder of the respiratory system' })).toBeVisible();
    await page.getByLabel('Code A').fill('F100-1');
    await page.getByLabel('Code B').fill('F10');
    await page.getByRole('button', { name: 'Test', exact: true }).click();
    await expect(page.getByText(/^A is subsumed by B\./)).toBeVisible();
    await capture(page, 'terminology-hierarchy');
    await page.getByRole('button', { name: '2 more children' }).click();
    await expect(page.getByRole('link', { name: /^F100-9 / })).toBeVisible();
    await page.getByLabel('Code B').fill('F100-2');
    await page.getByRole('button', { name: 'Test', exact: true }).click();
    await expect(page.getByText('Neither code falls under the other.')).toBeVisible();
});

test('the value sets, a page at a time, and one of them', async ({ page }) => {
    await page.goto('/terminology/value-sets');
    await expect(page.getByText('13 value sets')).toBeVisible();
    // A phone keeps room for the title beside or below the choice of the terminology.
    expect((await page.getByLabel('Title starts with').boundingBox())?.width).toBeGreaterThan(150);
    await expect(page.getByText('unknown')).toBeVisible();
    await capture(page, 'value-sets');
    await page.getByRole('button', { name: 'Next page' }).click();
    await expect(page.getByText('Example set 13')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Next page' })).toHaveCount(0);
    await page.getByRole('button', { name: 'First page' }).click();
    await page.getByRole('link', { name: /^Problem severity/ }).click();
    await expect(page.getByRole('cell', { name: 'Life threatening' })).toBeVisible();
    await expect(page.getByLabel('Code system')).toHaveValue('http://example.org/fhir/CodeSystem/severity');
});

test('the page says that the terminology extension of the CDR is off', async ({ page }) => {
    await page.goto('/terminology/value-sets?from=openehr');
    await expect(page.getByText('The terminology extension of the CDR is off.', { exact: false })).toBeVisible();
    await capture(page, 'value-sets-off');
});
