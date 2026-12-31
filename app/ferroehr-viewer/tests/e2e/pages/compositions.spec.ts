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
    await pick(page, 'Template', 'example.vital_signs.v2');
    await expect(page.getByRole('button', { name: /Template/ })).toHaveText(/Template\s*1/);
    await expect(page.getByRole('link', { name: 'Vital signs' }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Laboratory results' })).toHaveCount(0);
    await expect(page.getByText('2 compositions')).toBeVisible();
    await capture(page, 'record-compositions-narrowed');
});

test('what the patient wrote among the compositions of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await expect(page.getByText('mother (Robin Sample)').filter({ visible: true }).first()).toBeVisible();
    await pick(page, 'Composer', 'The patient');
    await expect(page.getByRole('button', { name: /Composer/ })).toHaveText(/Composer\s*1/);
    await expect(page.getByRole('link', { name: 'Admission note' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Vital signs' })).toHaveCount(0);
    await expect(page.getByText('The patient').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('1 composition', { exact: true })).toBeVisible();
    await capture(page, 'record-compositions-patient');
});
