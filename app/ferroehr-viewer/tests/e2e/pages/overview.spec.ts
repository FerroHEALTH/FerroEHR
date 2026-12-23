// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the overview reads the CDR', async ({ page }, info) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await expect(page.getByText('12,408').filter({ visible: true }).first()).toBeVisible();
    // The top bar's status pill is left out of a phone's top bar; the status card holds it there.
    if (info.project.name !== 'phone') {
        await expect(page.getByText('CDR up').filter({ visible: true }).first()).toBeVisible();
    }
    await expect(page.getByText('The CDR', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('org.example.vitals').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Nothing needs attention.')).toBeVisible();
    await expect(
        page.getByRole('alert').filter({ hasText: '2 production safeguards are open.' }),
        'the sandbox band',
    ).toBeVisible();
    await capture(page, 'overview');
});
