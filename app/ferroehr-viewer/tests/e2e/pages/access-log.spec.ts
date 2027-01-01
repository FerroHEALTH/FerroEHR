// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('the access log of a record and one entry', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions');
    // The sidebar has an Access log of its own, over every record.
    await page.locator('#main').getByRole('link', { name: 'Access log', exact: true }).click();
    await expect(page.getByText('7 of 8 accesses, last 30 days')).toBeVisible();
    await expect(page.getByText('Dr Alex Mock').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('No name you may read').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'record-access-log');
    const saved = page.waitForEvent('download');
    const asked = page.waitForRequest((request) => request.method() === 'POST');
    await page.getByRole('button', { name: 'Export the whole log' }).click();
    expect(new URL((await asked).url()).pathname, 'the address names no record').toBe('/access-log/export');
    expect((await saved).suggestedFilename()).toMatch(/^access-log-\d{4}-\d{2}-\d{2}\.json$/);
    await page.getByRole('switch', { name: 'Include the person’s own reads' }).click();
    await expect(page.getByText('8 accesses, last 30 days')).toBeVisible();
    await pick(page, 'Outcome', /Refused/);
    await expect(page.getByText('1 of 8 accesses, last 30 days')).toBeVisible();
    await capture(page, 'record-access-log-narrowed');
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access-log');
    await page
        .getByRole('link', { name: /^Open the entry recorded/ })
        .first()
        .click();
    await expect(page.getByRole('heading', { name: /^Read by Dr Pat Example/ })).toBeVisible();
    await expect(page.getByText('example-epd')).toBeVisible();
    await capture(page, 'record-access-log-entry');
});

test('the access log over another period, in parts', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access-log');
    await page.getByRole('combobox', { name: 'Period' }).click();
    await page.getByRole('option', { name: 'Last year' }).click();
    await expect(page).toHaveURL(/\/access-log\?days=365$/);
    await expect(page.getByText('7 of 8 accesses, last year')).toBeVisible();
    await page.getByRole('combobox', { name: 'Period' }).click();
    await page.getByRole('option', { name: 'Everything' }).click();
    await expect(page).toHaveURL(/\/access-log\?all=true$/);
    await expect(
        page.getByText(/^Accesses 1 to 1,000, everything the CDR holds\. There can be older ones\./),
    ).toBeVisible();
    await expect(page.getByText(/The filters narrow this part, not the whole period\.$/)).toBeVisible();
    await capture(page, 'record-access-log-period');
    await page.getByRole('link', { name: 'Older accesses' }).click();
    await expect(page).toHaveURL(/\/access-log\?all=true&offset=1000&at=/);
    await expect(page.getByText(/^Accesses 1,001 to 1,012, .* These are the oldest\./)).toBeVisible();
    await expect(page.getByRole('link', { name: 'Newer accesses' })).toBeVisible();
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access-log?from=2026-12-01&to=2026-12-18');
    await expect(page.getByText(/^7 of 8 accesses, 1/)).toBeVisible();
});
