// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('a record under restriction says so, and offers no way in', async ({ page }) => {
    await page.goto('/patients/5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368');
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
    await expect(page.getByText('Processing of this record is restricted (GDPR Art. 18).')).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Open this record on a justification' })).toHaveCount(0);
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await capture(page, 'record-restricted');
});

test('a refused record opens on a purpose and a reason, and closes again', async ({ page }) => {
    const record = '/patients/a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';
    await page.goto(record);
    await expect(page.getByRole('heading', { level: 2, name: 'Open this record on a justification' })).toBeVisible();
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('Choose a purpose the CDR accepts.')).toBeVisible();
    await expect(page.getByText('Give your reason in 1 to 1,000 characters, on one line.')).toBeVisible();
    // A full-page capture draws the sticky header where the page is scrolled to.
    await page.evaluate(() => window.scrollTo(0, 0));
    await capture(page, 'record-refused-form');
    await page.getByRole('radio', { name: 'Emergency treatment' }).click();
    await page.getByLabel('Your reason').fill('Handover from the emergency department');
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('The access policy did not admit the purpose and the reason you gave.')).toBeVisible();
    await page.getByRole('radio', { name: 'Treatment', exact: true }).click();
    await page.getByLabel('Your reason').fill('Handover from the emergency department');
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('You opened this record on a reason, until', { exact: false })).toBeVisible();
    await expect(page.getByText('You opened this record on a reason, until', { exact: false })).toBeInViewport();
    await expect(page.getByRole('heading', { level: 1, name: 'Robin Example' })).toBeInViewport({ ratio: 1 });
    await expect(page.getByText('Handover from the emergency department')).toHaveCount(0);
    await expect(page).toHaveURL(new RegExp(`${record}$`));
    await capture(page, 'record-justified');
    await page.getByRole('button', { name: 'End now' }).click();
    await expect(page).toHaveURL(/\/patients$/);
    await expect(page.getByText('You closed the record you opened on a reason.')).toBeVisible();
    await page.goto(record);
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
});
