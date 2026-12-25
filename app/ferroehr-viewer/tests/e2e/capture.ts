// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/** The bar at the foot of a phone's screen that holds the page's main action. */
const BAR = '[data-slot="page-actions"]';

/** The most stops a page may have before the walk through it counts as one that never ends. */
const STOPS = 500;

/**
 * Walks through the page with Tab, as a keyboard's user does, and holds every stop to WCAG 2.2
 * SC 2.4.11: the bar at the foot of the screen never hides the whole of the element that has the
 * focus. The focus and the scroll are put back as they were.
 */
async function focusStaysInSight(page: Page, name: string) {
    const before = await page.evaluateHandle(() => document.activeElement);
    const seen = await page.evaluateHandle(() => new Set<Element | null>());
    const hidden: string[] = [];
    let ended = false;
    for (let stop = 0; stop < STOPS && !ended; stop += 1) {
        await page.keyboard.press('Tab');
        const at = await page.evaluate(
            ([bar, stops]) => {
                const element = document.activeElement;
                // A date field takes several stops of its own, so only a return after another stop ends the walk.
                const returned = stops.has(element) && [...stops].at(-1) !== element;
                stops.add(element);
                const cover = document.querySelector(bar)?.getBoundingClientRect();
                if (!element || !cover || element === document.body || element.closest(bar))
                    return { returned, under: null };
                const { top, bottom } = element.getBoundingClientRect();
                const under = top >= cover.top && Math.min(bottom, window.innerHeight) <= cover.bottom;
                return { returned, under: under ? element.outerHTML.slice(0, 200) : null };
            },
            [BAR, seen] as const,
        );
        ended = at.returned;
        if (at.under !== null && !ended) hidden.push(at.under);
    }
    expect(hidden, `the focus behind the bar of ${name}`).toEqual([]);
    expect(ended, `Tab comes round on ${name}`).toBe(true);
    await before.evaluate((element) => {
        if (element instanceof HTMLElement && element !== document.body) element.focus({ preventScroll: true });
        else if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        window.scrollTo({ top: 0, behavior: 'instant' });
    });
}

/**
 * Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA and to the width of
 * its screen, so a wide table scrolls in its own block. An open menu is captured in the viewport: a
 * full-page capture resizes the page, which closes it. A full-page capture photographs past the
 * screen at scroll 0, where the phone's sticky action bar sits on the first screen's edge, so a
 * taller page with that bar is laid out in a screen as tall as itself. axe reads that same page: on
 * the phone's own screen it passes a link that lies behind the bar without measuring it, and the row
 * at the bar's edge depends on the scroll. What the bar covers on the phone's own screen has its own
 * check, `focusStaysInSight`. Playwright ends each running transition before it takes the picture,
 * so a capture shows the page at rest.
 */
export async function capture(page: Page, name: string, { fullPage = true }: { fullPage?: boolean } = {}) {
    await page.waitForLoadState('networkidle');
    // A page left scrolled would draw its sidebar and its sticky headers in the middle of the picture.
    if (fullPage) await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
    const screen = page.viewportSize();
    const tall = await page.evaluate(() => document.documentElement.scrollHeight);
    const stretch = fullPage && screen !== null && tall > screen.height && (await page.locator(BAR).isVisible());
    if (stretch && screen) await page.setViewportSize({ width: screen.width, height: tall });
    await page.screenshot({
        path: `screens/${test.info().project.name}/${name}.png`,
        fullPage,
        animations: 'disabled',
    });
    const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
    if (stretch && screen) await page.setViewportSize(screen);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(wide, `the width of ${name}`).toBeLessThanOrEqual(screen?.width ?? wide);
    expect(axe.violations, `axe on ${name}`).toEqual([]);
    // Behind an open dialog the page takes no focus.
    if (stretch && (await page.locator(BAR).evaluate((bar) => bar.closest('[inert], [aria-hidden="true"]') === null)))
        await focusStaysInSight(page, name);
}
