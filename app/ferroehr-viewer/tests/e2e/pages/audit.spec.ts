// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the audit trail', async ({ page }) => {
    await page.goto('/audit');
    await expect(page.getByRole('heading', { level: 1, name: 'Audit trail' })).toBeVisible();
    await expect(page.getByText('Jordan Sample').first()).toBeVisible();
    await expect(page.getByText('svc-ferrotask').filter({ visible: true }).first()).toBeVisible();
    // The same id in another namespace is another patient, whom the list does not hold.
    await expect(page.getByText('Not in the patient list').filter({ visible: true })).toHaveCount(1);
    await expect(page.getByText('SYN-000-4821')).toHaveCount(0);
    await expect(page.getByText('Reading the audit trail is itself logged.')).toBeVisible();
    await capture(page, 'audit');
});

test('the audit trail narrowed to its failures', async ({ page }) => {
    await page.goto('/audit');
    await page.getByRole('button', { name: 'Outcome' }).click();
    await page.getByRole('option', { name: 'Failures' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByText('Minor failure').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('svc-ferrotask')).toHaveCount(0);
    await capture(page, 'audit-failures');
});

test('the audit trail narrowed to one principal', async ({ page }) => {
    await page.goto('/audit');
    await page.getByPlaceholder('Principal…').fill('svc-lab-interface');
    await page.getByPlaceholder('Principal…').press('Enter');
    await expect(page).toHaveURL(/principal=svc-lab-interface/);
    await expect(page.getByText('svc-ferrotask')).toHaveCount(0);
    await expect(page.getByText('svc-lab-interface').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'audit-principal');
});

test('the audit trail exported as the FHIR Bundle of the CDR', async ({ page }) => {
    await page.goto('/audit?failures=true');
    const link = page.getByRole('link', { name: 'Export' });
    const href = await link.getAttribute('href');
    expect(href).toMatch(/^\/audit\/export\?.*failures=true/);
    const answer = await page.request.get(href ?? '');
    expect(answer.headers()['content-type']).toBe('application/fhir+json');
    expect(answer.headers()['cache-control']).toBe('no-store');
    expect((await answer.json()).resourceType).toBe('Bundle');
    const downloaded = page.waitForEvent('download');
    await link.click();
    expect((await downloaded).suggestedFilename()).toMatch(/^audit-trail-\d{4}-\d{2}-\d{2}-\d{4}-\d{2}-\d{2}\.json$/);
});
