// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('retention', async ({ page }) => {
    await page.goto('/retention');
    await expect(page.getByRole('heading', { level: 1, name: 'Retention' })).toBeVisible();
    await expect(page.getByText('WGBO art. 7:454 lid 3 BW, minors').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('30 years').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Compositions · Medical-Imaging').first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Robin Example' }).first()).toBeVisible();
    // Two periods of one record and one kind are two rows, told apart by what they are keyed on.
    await expect(page.getByText(/Laboratory-Reports · example\.registry/).filter({ visible: true })).toHaveCount(1);
    // Four periods of two records: the number counts the records. A phone draws the numbers as a list.
    const due = page
        .locator('dl > div, [data-slot="card"]:not(:has(dl))')
        .filter({ hasText: 'EHRs past their period, no hold' })
        .filter({ visible: true });
    await expect(due.locator('p, dd').filter({ hasText: /^2$/ })).toBeVisible();
    await capture(page, 'retention');
});

test('a retention rule is added from the sheet', async ({ page }) => {
    await page.goto('/retention');
    await page.getByRole('button', { name: 'Add a rule' }).click();
    await expect(page.getByRole('dialog', { name: 'Add a retention rule' })).toBeVisible();
    await page.getByLabel('Jurisdiction').fill('NL');
    await page.getByRole('radio', { name: 'Compositions' }).click();
    await page.getByLabel('Category').fill('Medical-Imaging');
    await page.getByLabel('Keeps, in years').fill('15');
    await page.getByLabel('Ground').fill('Example hospital imaging policy');
    await capture(page, 'retention-rule', { fullPage: false });
    await page.getByRole('button', { name: 'Add rule', exact: true }).click();
    await expect(page.getByText('The CDR added the retention rule.')).toBeVisible();
    await expect(page.getByRole('dialog', { name: 'Add a retention rule' })).toBeHidden();
});
