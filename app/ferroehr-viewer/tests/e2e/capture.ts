// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/**
 * Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA and to the width of
 * its screen, so a wide table scrolls in its own block. An open menu is captured in the viewport: a
 * full-page capture resizes the page, which closes it. A full-page capture photographs past the
 * screen at scroll 0, where the phone's sticky action bar sits on the first screen's edge, so a
 * taller page with that bar is laid out in a screen as tall as itself. Playwright ends each running
 * transition before it takes the picture, so a capture shows the page at rest.
 */
export async function capture(page: Page, name: string, { fullPage = true }: { fullPage?: boolean } = {}) {
    await page.waitForLoadState('networkidle');
    // A page left scrolled would draw its sidebar and its sticky headers in the middle of the picture.
    if (fullPage) await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
    const screen = page.viewportSize();
    const tall = await page.evaluate(() => document.documentElement.scrollHeight);
    const stretch =
        fullPage &&
        screen !== null &&
        tall > screen.height &&
        (await page.locator('[data-slot="page-actions"]').isVisible());
    if (stretch && screen) await page.setViewportSize({ width: screen.width, height: tall });
    await page.screenshot({
        path: `screens/${test.info().project.name}/${name}.png`,
        fullPage,
        animations: 'disabled',
    });
    if (stretch && screen) await page.setViewportSize(screen);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(wide, `the width of ${name}`).toBeLessThanOrEqual(screen?.width ?? wide);
    const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
    expect(axe.violations, `axe on ${name}`).toEqual([]);
}
