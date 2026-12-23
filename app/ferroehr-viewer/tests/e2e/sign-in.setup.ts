// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test as setup } from '@playwright/test';

import { SCREENS, userOf } from './user';

// The provider of `provider.ts` signs the user in at once, so the sign-in is the round trip
// through `/login`, `/authorize` and `/auth/callback` back to the dashboard. The screens run side by
// side and a notice is told once per session, so each screen has a session of its own.
for (const screen of SCREENS) {
    setup(`the user signs in for ${screen}`, async ({ page }) => {
        await page.goto('/login');
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
        await page.context().storageState({ path: userOf(screen) });
    });
}
