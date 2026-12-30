// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { TWIN_EHRS } from './apart';
import { ARCHIVED_EHR } from './archived';
import { BRANCHED } from './branched';

const RECORD = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';

/** The pages whose notes and states say what a list lacks or what still holds, captured in Dutch too. */
const NOTED: [string, string][] = [
    ['left-out-summary', `/patients/${TWIN_EHRS[0]}`],
    ['left-out-medication', `/patients/${TWIN_EHRS[0]}/medication`],
    ['other-record-compositions', `/patients/${TWIN_EHRS[1]}/compositions`],
    ['archived-legal-marks', `/patients/${ARCHIVED_EHR}/legal-marks`],
    ['record-legal-marks', `${RECORD}/legal-marks`],
    ['record-care', `${RECORD}/care?at=2026-12-18`],
    ['branch-versions', `${RECORD}/compositions/${BRANCHED}::example.cdr::1.1.1/versions`],
];

/** Every page that draws a table, by the name its captures take. */
const PAGES: [string, string][] = [
    ...NOTED,
    ['patients', '/patients'],
    ['parties', '/parties'],
    ['party', '/parties/1f00aa00-0000-4000-8000-000000000002/relationships'],
    ['membership', '/memberships/6f00ff00-0000-4000-8000-000000000001'],
    ['party-details', '/parties/1f00aa00-0000-4000-8000-000000000002'],
    ['archetypes', '/archetypes'],
    ['templates', '/templates'],
    ['template-web', '/templates/Example%20vital%20signs.v1/web'],
    ['template-compositions', '/templates/Example%20vital%20signs.v1/compositions'],
    ['stored-queries', '/queries/stored'],
    ['stored-query', '/queries/stored/org.example.vitals::latest_blood_pressure'],
    ['stored-query-versions', '/queries/stored/org.example.vitals::latest_blood_pressure/versions'],
    ['grants', '/access-policy/grants'],
    ['role', '/access-policy/grants/3c00cc00-0000-4000-8000-000000000001'],
    ['registers', '/access-policy/registers'],
    ['access-policy', '/access-policy'],
    ['access-policy-versions', '/access-policy/versions'],
    ['access-policy-version', '/access-policy/versions/1'],
    ['access-policy-edit', '/access-policy/edit'],
    ['access-log', '/access-log'],
    ['audit', '/audit'],
    ['audit-record', '/audit/access-log-4711'],
    ['retention', '/retention'],
    ['record-summary', RECORD],
    ['record-problems', `${RECORD}/problems`],
    ['record-medication', `${RECORD}/medication`],
    ['record-results', `${RECORD}/results`],
    ['record-compositions', `${RECORD}/compositions`],
    ['composition-versions', `${RECORD}/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/versions`],
    ['record-contributions', `${RECORD}/contributions`],
    ['record-access', `${RECORD}/access`],
    ['record-access-edit', `${RECORD}/access/edit`],
    ['record-access-log', `${RECORD}/access-log`],
    ['record-tags', `${RECORD}/tags`],
];

/** The pages whose table shows every column at each width with nothing to scroll to. */
const WHOLE = ['patients', 'record-access-edit'];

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

/** What the reader cannot see of the tables on screen: the first column or the header row. */
function lost(page: Page): Promise<string[]> {
    return page.evaluate(() => {
        const found: string[] = [];
        const drawn = (cell: Element | null, table: Element) => {
            if (!cell) return true;
            const box = cell.getBoundingClientRect();
            const at = document.elementFromPoint(box.left + 6, box.top + box.height / 2);
            return at !== null && table.contains(at);
        };
        for (const table of document.querySelectorAll('table')) {
            const box = table.getBoundingClientRect();
            if (box.width === 0 || box.bottom < 240 || box.top > innerHeight - 80) continue;
            if (!drawn(table.querySelector('thead th'), table)) {
                found.push(`${table.caption?.textContent ?? 'a table'}: its header row or first column is hidden`);
            }
        }
        return found;
    });
}

/** Captures `path` as it opens and scrolled to the corner, and holds its tables to the screen. */
async function check(page: Page, path: string, name: string) {
    await page.goto(path);
    await page.waitForLoadState('networkidle');
    await expect(page.locator('table').first()).toBeVisible();
    await page.screenshot({ path: `screens/tables/${name}.png`, animations: 'disabled' });
    await scrollToTheCorner(page);
    await page.screenshot({ path: `screens/tables/${name}-scrolled.png`, animations: 'disabled' });
    const wide = await page.evaluate(() => document.documentElement.scrollWidth);
    expect.soft(wide, 'the page is no wider than its screen').toBeLessThanOrEqual(page.viewportSize()?.width ?? 0);
    expect.soft(await lost(page)).toEqual([]);
}

test.describe('tables with real-size content', () => {
    for (const [name, path] of PAGES) {
        for (const width of WIDTHS) {
            test(`${name} at ${width} px`, async ({ page }, info) => {
                test.skip(info.project.name !== 'desktop', 'the width is the test');
                await page.setViewportSize({ width, height: 900 });
                if (WHOLE.includes(name)) {
                    await page.goto(path);
                    await page.waitForLoadState('networkidle');
                    const beyond = await page.evaluate(() => {
                        const place = document.querySelector('table')?.parentElement;
                        return place ? place.scrollWidth - place.clientWidth : -1;
                    });
                    expect.soft(beyond, 'the pixels of the table beyond its place').toBe(0);
                }
                await check(page, path, `${name}-${width}`);
            });
        }
        test(`${name} on a phone`, async ({ page }, info) => {
            test.skip(info.project.name !== 'phone', 'the phone is the test');
            await check(page, path, `${name}-phone`);
        });
    }
});

test.describe('in Dutch', () => {
    test.use({ locale: 'nl-NL' });

    for (const [name, path] of NOTED) {
        test(`${name} in Dutch`, async ({ page }, info) => {
            test.skip(info.project.name === 'desktop-dark', 'the words are the test');
            const phone = info.project.name === 'phone';
            if (!phone) await page.setViewportSize({ width: WIDTHS[0] ?? 1280, height: 900 });
            await check(page, path, `${name}-nl${phone ? '-phone' : ''}`);
        });
    }
});
