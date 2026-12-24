// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the audit categories and their versions', async ({ page }) => {
    await page.goto('/access-policy/audit-categories');
    await expect(page.getByRole('heading', { level: 1, name: 'Audit categories' })).toBeVisible();
    await expect(page.getByText('International Patient Summary: Patient-Summaries')).toBeVisible();
    await expect(page.getByText('Example consent form: No category')).toBeVisible();
    await capture(page, 'audit-categories');
    await page.getByRole('button', { name: 'Show version 0' }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Version 0' })).toBeVisible();
});

test('the access delay is replaced, and a refusal is in the words of the CDR', async ({ page }) => {
    await page.goto('/access-policy/access-delay');
    await expect(page.getByText('72h')).toBeVisible();
    await capture(page, 'access-delay');
    await page.getByRole('button', { name: 'Edit' }).click();
    const document = page.getByLabel('Document', { exact: true });
    await document.fill('{ "enabled": true');
    await page.getByRole('button', { name: 'Replace the register' }).click();
    await expect(page.getByText('This is not valid JSON.')).toBeVisible();
    await document.fill('{ "enabled": true, "categories": [], "max_delay": null }');
    await page.getByRole('button', { name: 'Replace the register' }).click();
    await expect(page.getByText('max_delay must be a whole number of hours')).toBeVisible();
    await capture(page, 'access-delay-edit');
    await document.fill('{ "enabled": true, "categories": ["Laboratory-Reports"], "max_delay": "48h" }');
    await page.getByRole('button', { name: 'Replace the register' }).click();
    await expect(page.getByText('The CDR replaced the register.')).toBeVisible();
});
