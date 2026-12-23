// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the help page states the build and the CDR', async ({ page }) => {
    await page.goto('/help');
    await expect(page.getByText('laravel-rust')).toBeVisible();
    await expect(page.getByText('FerroEHR 6.0.0, ITS-REST 1.1.0').first()).toBeVisible();
    await expect(page.getByText('Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands', { exact: true })).toBeVisible();
    await capture(page, 'help');
});
