// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the summary of a record', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Jordan Sample' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('Community-acquired pneumonia')).toBeVisible();
    await expect(page.getByText('Amoxicillin 500 mg')).toBeVisible();
    await expect(page.getByText('3 active, 5 resolved')).toBeVisible();
    await expect(page.getByText('4 active', { exact: true })).toBeVisible();
    await expect(page.getByText('NEWS2 score 5', { exact: false })).toBeVisible();
    await expect(page.getByText('38.6', { exact: true })).toBeVisible();
    await expect(page.getByText('Your view is logged')).toBeVisible();
    await capture(page, 'record-summary');
});

test('the problems of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'All 8 problems of this record' }).click();
    await expect(page.getByRole('link', { name: 'Essential hypertension' })).toBeVisible();
    await expect(page.getByText('Appendicitis')).toBeHidden();
    await capture(page, 'record-problems');
    await page.getByRole('tab', { name: /Resolved/ }).click();
    await expect(page.getByRole('link', { name: 'Appendicitis' })).toBeVisible();
    await capture(page, 'record-problems-resolved');
});

test('the medication of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Medication', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Enoxaparin 40 mg' })).toBeVisible();
    await expect(page.getByText('Stopped', { exact: true }).filter({ visible: true })).toBeVisible();
    await capture(page, 'record-medication');
});

test('the laboratory results of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Results', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'C-reactive protein' })).toBeVisible();
    await expect(page.getByText('reference range 0 to 10', { exact: false })).toBeVisible();
    await capture(page, 'record-results');
    await page.getByRole('button', { name: /Potassium/ }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Potassium' })).toBeVisible();
    await capture(page, 'record-results-potassium');
});
