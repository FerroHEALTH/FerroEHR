// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test as setup } from '@playwright/test';

import { USER } from './user';

// The provider of `provider.ts` signs the user in at once, so the sign-in is the round trip
// through `/login`, `/authorize` and `/auth/callback` back to the dashboard.
setup('the user signs in', async ({ page }) => {
    await page.goto('/login');
    await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
    await page.context().storageState({ path: USER });
});
