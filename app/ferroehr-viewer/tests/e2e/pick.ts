// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Locator } from '@playwright/test';

/**
 * Clicks an option of an open menu or list once its opening animation has ended. Playwright finds a
 * moving option not stable, and scrolls it to another place on its next try, which leaves the page
 * behind the menu scrolled in every capture that follows. An endless animation, such as a spinner's,
 * is not waited for.
 */
export async function pick(option: Locator) {
    await option.waitFor();
    await option.evaluate(async () => {
        const ending = document
            .getAnimations()
            .filter((animation) => animation.effect?.getComputedTiming().endTime !== Infinity);
        await Promise.allSettled(ending.map((animation) => animation.finished));
    });
    await option.click();
}
