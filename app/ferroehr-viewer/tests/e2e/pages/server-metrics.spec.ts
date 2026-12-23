// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the metrics page reads the slowest routes from the histogram', async ({ page }) => {
    await page.goto('/server/metrics');
    await expect(page.getByText('POST /query/aql')).toBeVisible();
    await expect(page.getByText('pool=runtime, state=idle').filter({ visible: true })).toBeVisible();
    await capture(page, 'server-metrics');
});
