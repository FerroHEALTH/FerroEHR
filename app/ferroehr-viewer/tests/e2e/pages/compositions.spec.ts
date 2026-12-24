// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('the compositions of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'All 214 compositions of this record' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('example.lab_report.v3').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('214 compositions')).toBeVisible();
    await capture(page, 'record-compositions');
});

test('the compositions of a record narrowed by a template', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('button', { name: 'Template' }).click();
    await pick(page.getByRole('option', { name: 'example.vital_signs.v2' }));
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: /Template/ })).toHaveText(/Template\s*1/);
    await expect(page.getByRole('link', { name: 'Vital signs' }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Laboratory results' })).toHaveCount(0);
    await expect(page.getByText('2 compositions')).toBeVisible();
    await capture(page, 'record-compositions-narrowed');
});
