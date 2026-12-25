// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, type Locator, type Page } from '@playwright/test';

/**
 * Clicks an item of an open menu or list once the list has opened. Playwright tries an item that
 * still moves again and then scrolls it to the middle of the screen, which turns a list above its
 * button to below it, away from under the click, and leaves the page behind it scrolled in the next
 * capture. An endless animation, such as a spinner's, is not waited for.
 */
export async function choose(item: Locator) {
    await item.waitFor();
    await item.evaluate(async () => {
        const opening = document
            .getAnimations()
            .filter((motion) => motion.effect?.getComputedTiming().endTime !== Infinity);
        await Promise.allSettled(opening.map((motion) => motion.finished));
    });
    await item.click();
}

/** Picks `option` in the filter `title` of a data table, and closes its list. */
export async function pick(page: Page, title: string, option: string | RegExp) {
    await page.getByRole('button', { name: title }).click();
    await choose(page.getByRole('option', { name: option }));
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
}
