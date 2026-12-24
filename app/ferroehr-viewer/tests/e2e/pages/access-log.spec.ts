// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('the access log of a record and one entry', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions');
    // The sidebar has an Access log of its own, over every record.
    await page.locator('#main').getByRole('link', { name: 'Access log', exact: true }).click();
    await expect(page.getByText('7 accesses, last 30 days')).toBeVisible();
    await expect(page.getByText('Dr Alex Mock').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'record-access-log');
    const saved = page.waitForEvent('download');
    const asked = page.waitForRequest((request) => request.method() === 'POST');
    await page.getByRole('button', { name: 'Export the whole log' }).click();
    expect(new URL((await asked).url()).pathname, 'the address names no record').toBe('/access-log/export');
    expect((await saved).suggestedFilename()).toMatch(/^access-log-\d{4}-\d{2}-\d{2}\.json$/);
    await page.getByRole('switch', { name: 'Include the person’s own reads' }).click();
    await expect(page.getByText('8 accesses, last 30 days')).toBeVisible();
    await page.getByRole('button', { name: 'Outcome' }).click();
    await pick(page.getByRole('option', { name: /Refused/ }));
    await page.keyboard.press('Escape');
    await expect(page.getByText('1 access, last 30 days')).toBeVisible();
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
