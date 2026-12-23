// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the server overview reads the management surface', async ({ page }) => {
    await page.goto('/');
    await page
        .getByRole('alert')
        .filter({ hasText: 'production safeguards are open.' })
        .getByRole('link', { name: 'Review' })
        .click();
    await expect(page).toHaveURL(/\/server$/);
    await expect(page.getByRole('heading', { name: 'Production safeguards' })).toBeVisible();
    await expect(page.getByText('2 open')).toBeVisible();
    await expect(
        page.getByRole('cell', { name: 'A separate database credential for schema preparation' }),
    ).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Accepted', exact: true })).toBeVisible();
    await expect(page.getByText('Audit sink: ATNA syslog')).toBeVisible();
    await expect(page.getByText('4f1c2a9')).toBeVisible();
    await expect(page.getByText('Fixes until Dec 2031')).toBeVisible();
    await capture(page, 'server');
});
