// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

const RECORD = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';

/** A version of a CDR whose system id is as long as a hospital's host name. */
const LONG_ID = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::cdr.north-region-teaching-hospital.example.org::2';

/** Every form page with a card, by the name of its test. */
const PAGES: [string, string][] = [
    ['composition-edit', `${RECORD}/compositions/${LONG_ID}/edit`],
    ['composition-new', `${RECORD}/compositions/new?template=Example%20vital%20signs.v1`],
    ['composition-new-summary', `${RECORD}/compositions/new?template=Example%20patient%20summary.v1`],
    ['contribution-new', `${RECORD}/contributions/new`],
    ['directory-edit', `${RECORD}/directory/edit`],
    ['status', `${RECORD}/status`],
    ['access-edit', `${RECORD}/access/edit`],
    ['party-new', '/parties/new'],
];

/**
 * The texts of the cards that run past the inner edge of their card. A text in a block that scrolls,
 * or that is cut on purpose, ends where that block ends, and one for a screen reader alone is a
 * pixel wide.
 */
function pastTheirCard(page: Page): Promise<string[]> {
    return page.evaluate(() => {
        const found: string[] = [];
        for (const content of document.querySelectorAll('[data-slot="card-content"], [data-slot="card-header"]')) {
            const inner = content.getBoundingClientRect().right - parseFloat(getComputedStyle(content).paddingRight);
            const walk = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
            for (let text = walk.nextNode(); text; text = walk.nextNode()) {
                let held = false;
                for (let place = text.parentElement; place && place !== content; place = place.parentElement) {
                    held ||= getComputedStyle(place).overflowX !== 'visible';
                }
                if (held || !text.textContent?.trim()) continue;
                const range = document.createRange();
                range.selectNodeContents(text);
                const right = Math.max(...Array.from(range.getClientRects(), (box) => box.right));
                if (right > inner + 1) found.push(`${text.textContent.trim()}: ${Math.round(right - inner)} px`);
            }
        }
        return found;
    });
}

for (const [name, path] of PAGES) {
    test(`every text of ${name} stays inside its card`, async ({ page }, info) => {
        const own = page.viewportSize();
        const widths = info.project.name === 'phone' ? [own?.width ?? 412] : [1280, own?.width ?? 1440];
        for (const width of widths) {
            await page.setViewportSize({ width, height: own?.height ?? 900 });
            await page.goto(path);
            await page.waitForLoadState('networkidle');
            await expect(page.locator('[data-slot="card-content"]').first()).toBeVisible();
            expect.soft(await pastTheirCard(page), `${name} at ${width} px`).toEqual([]);
        }
    });
}

test('a long version id breaks inside its card', async ({ page }, info) => {
    if (info.project.name !== 'phone') await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`${RECORD}/compositions/${LONG_ID}/edit`);
    const id = page.getByTitle(LONG_ID);
    await expect(id).toHaveText('8f1c2d3e…::cdr.north-region-teaching-hospital.example.org::2');
    await capture(page, 'composition-edit-long-id');
});
