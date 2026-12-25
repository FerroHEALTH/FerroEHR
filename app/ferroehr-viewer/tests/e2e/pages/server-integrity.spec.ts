// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the integrity check names each version whose copies disagree', async ({ page }) => {
    await page.goto('/server/integrity');
    await page.getByRole('button', { name: 'Verify now' }).click();
    await expect(page.getByText('Mismatches found')).toBeVisible();
    await expect(page.getByText('content_differs')).toBeVisible();
    await capture(page, 'server-integrity');
});

test('a check says how far it is, and that it stopped when its answer is cut off', async ({ page, request }, info) => {
    const digits = Buffer.from(info.testId).toString('hex');
    const ehr = `00000000-0000-4000-8000-${`${digits}${String(info.retry)}`.padStart(12, '0').slice(-12)}`;
    await page.goto('/server/integrity');
    // The capture waits for an idle network, which the held answer keeps from coming.
    await page.waitForLoadState('networkidle');
    await page.getByRole('radio', { name: 'One EHR' }).click();
    await page.getByLabel('EHR id').fill(ehr);
    await page.getByRole('button', { name: 'Verify now' }).click();
    await expect(page.getByText('Checking', { exact: true })).toBeVisible();
    await expect(page.getByText('48,500')).toBeVisible();
    await capture(page, 'server-integrity-at-work');
    const cut = await request.post('http://127.0.0.1:18080/stub/integrity/cut', {
        headers: { 'content-type': 'text/plain' },
        data: ehr,
    });
    expect(cut.status()).toBe(204);
    await expect(page.getByText('Stopped', { exact: true })).toBeVisible();
    await expect(page.getByText('Passed', { exact: true })).toBeHidden();
    await capture(page, 'server-integrity-stopped');
});

test('a sweep that read no version does not pass', async ({ page }) => {
    await page.goto('/server/integrity');
    await page.getByRole('radio', { name: 'One EHR' }).click();
    await page.getByLabel('EHR id').fill('00000000-0000-4000-8000-000000000000');
    await page.getByRole('button', { name: 'Verify now' }).click();
    await expect(page.getByText('Nothing to check')).toBeVisible();
    await expect(page.getByText('Passed')).toHaveCount(0);
    await capture(page, 'server-integrity-nothing');
});
