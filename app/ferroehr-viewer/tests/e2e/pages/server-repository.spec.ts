// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the repository names its identity and contents', async ({ page }) => {
    await page.goto('/server/repository');
    await expect(page.getByText('cdr.example.org', { exact: true })).toBeVisible();
    // The EHRs, the compositions and the parties, each its own read of the CDR.
    for (const count of ['12,408', '486,213', '1,206'])
        await expect(page.getByText(count, { exact: true })).toBeVisible();
    for (const command of ['ferroehr dump', 'ferroehr load', 'ferroehr integrity verify'])
        await expect(page.getByText(command, { exact: true })).toBeVisible();
    await capture(page, 'server-repository');
});
