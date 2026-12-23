// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the repository names its identity and contents', async ({ page }) => {
    await page.goto('/server/repository');
    await expect(page.getByText('cdr.example.org', { exact: true })).toBeVisible();
    await expect(page.getByText('1,204,880')).toBeVisible();
    await capture(page, 'server-repository');
});
