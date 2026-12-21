// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/**
 * Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA. An open menu is
 * captured in the viewport: a full-page capture resizes the page, which closes it. A full-page
 * capture photographs past the screen at scroll 0, where the phone's sticky action bar sits on the
 * first screen's edge, so a taller page with that bar is laid out in a screen as tall as itself.
 */
export async function capture(page: Page, name: string, { fullPage = true }: { fullPage?: boolean } = {}) {
    await page.waitForLoadState('networkidle');
    const screen = page.viewportSize();
    const tall = await page.evaluate(() => document.documentElement.scrollHeight);
    const stretch =
        fullPage &&
        screen !== null &&
        tall > screen.height &&
        (await page.locator('[data-slot="page-actions"]').isVisible());
    if (stretch && screen) await page.setViewportSize({ width: screen.width, height: tall });
    await page.screenshot({ path: `screens/${test.info().project.name}/${name}.png`, fullPage });
    if (stretch && screen) await page.setViewportSize(screen);
    const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
    expect(axe.violations, `axe on ${name}`).toEqual([]);
}
