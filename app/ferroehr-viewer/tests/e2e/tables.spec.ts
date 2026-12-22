// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

const RECORD = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';

/** Every page that draws a table, by the name its captures take. */
const PAGES: [string, string][] = [
    ['patients', '/patients'],
    ['parties', '/parties'],
    ['person', '/parties/1f00aa00-0000-4000-8000-000000000003'],
    ['stored-queries', '/queries/stored'],
    ['stored-query', '/queries/stored/org.example.vitals::latest_blood_pressure'],
    ['stored-query-versions', '/queries/stored/org.example.vitals::latest_blood_pressure/versions'],
    ['grants', '/access-policy/grants'],
    ['registers', '/access-policy/registers'],
    ['audit', '/audit'],
    ['record-summary', RECORD],
    ['record-problems', `${RECORD}/problems`],
    ['record-medication', `${RECORD}/medication`],
    ['record-results', `${RECORD}/results`],
    ['record-compositions', `${RECORD}/compositions`],
    ['record-contributions', `${RECORD}/contributions`],
    ['record-access', `${RECORD}/access`],
    ['record-access-log', `${RECORD}/access-log`],
    ['record-tags', `${RECORD}/tags`],
];

/** The widths a reader's window has: a small laptop's and the hosted sandbox report's. */
const WIDTHS = [1280, 1508];

/** Scrolls the page to its end and each table to its right edge. */
async function scrollToTheCorner(page: Page) {
    await page.evaluate(() => {
        for (const table of document.querySelectorAll('table')) {
            for (let place = table.parentElement; place; place = place.parentElement) {
                if (place.scrollWidth > place.clientWidth) place.scrollLeft = place.scrollWidth;
            }
        }
        window.scrollTo({ top: document.documentElement.scrollHeight });
    });
}

/** The tables on screen whose first column or header row the reader cannot see. */
function lost(page: Page): Promise<string[]> {
    return page.evaluate(() => {
        const found: string[] = [];
        for (const table of document.querySelectorAll('table')) {
            const box = table.getBoundingClientRect();
            if (box.width === 0 || box.bottom <= 120 || box.top >= innerHeight) continue;
            const main = table.closest('main')?.getBoundingClientRect().left ?? 0;
            const cell = table.querySelector('tbody tr > *')?.getBoundingClientRect();
            if (cell && cell.left < main) found.push('its first column is out of sight');
            const head = table.querySelector('thead')?.getBoundingClientRect();
            if (head && head.top < 0) found.push('its header row is out of sight');
        }
        return found;
    });
}

test.describe('tables with real-size content', () => {
    for (const [name, path] of PAGES) {
        for (const width of WIDTHS) {
            test(`${name} at ${width} px`, async ({ page }, info) => {
                test.skip(info.project.name !== 'desktop', 'the widths are the test');
                await page.setViewportSize({ width, height: 900 });
                await page.goto(path);
                await page.waitForLoadState('networkidle');
                await expect(page.locator('table').first()).toBeVisible();
                await page.screenshot({ path: `screens/tables/${name}-${width}.png` });
                await scrollToTheCorner(page);
                await page.screenshot({ path: `screens/tables/${name}-${width}-scrolled.png` });
                const wide = await page.evaluate(() => document.documentElement.scrollWidth);
                expect(wide, 'the page is no wider than the screen').toBeLessThanOrEqual(width);
                expect(await lost(page)).toEqual([]);
            });
        }
    }
});
