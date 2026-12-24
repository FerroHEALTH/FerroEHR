// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, type Page } from '@playwright/test';

/**
 * Picks `option` in the filter `title` of a data table, and closes its list. The click waits until the
 * list has opened: Playwright tries an item that still moves again and then scrolls it to the middle
 * of the screen, which turns a list above its button to below it, away from under the click.
 */
export async function pick(page: Page, title: string, option: string | RegExp) {
    await page.getByRole('button', { name: title }).click();
    await page
        .locator('[data-slot="popover-content"]')
        .evaluate((list) => Promise.allSettled(list.getAnimations().map((motion) => motion.finished)));
    await page.getByRole('option', { name: option }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
}
