// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

// Two CDR accounts of the stub, which reads the same invented record to both.
const ONE = 'synthetic-one';
const TWO = 'synthetic-two';

const RECORD = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/problems';
const KEY = 'ferroehr_viewer_return';

test.use({ storageState: { cookies: [], origins: [] } });

async function signIn(page: Page, user: string) {
    await page.goto('/sign-in');
    await page.getByLabel('Username').fill(user);
    await page.getByLabel('Password').fill('synthetic-password');
    await page.getByRole('button', { name: /Sign in/ }).click();
}

/**
 * Ends the session on the server and leaves this browser its cookie, which then names a session that
 * ended. The viewer reads only cookies it sealed itself, so an invented value would name none.
 */
async function endSession(page: Page) {
    const cookies = (await page.context().cookies()).filter(({ name }) => name === 'ferroehr_viewer_session');
    expect(cookies, 'the session has its cookie').toHaveLength(1);
    const left = await page.evaluate(async () => {
        const token = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content ?? '';
        const answer = await fetch('/logout', {
            method: 'POST',
            body: new URLSearchParams({ _token: token }),
            redirect: 'manual',
        });
        return answer.type;
    });
    expect(left, 'the server ends the session and sends the browser on').toBe('opaqueredirect');
    await page.context().addCookies(cookies);
}

/** Opens a record as `ONE` and ends the session, as the server does when nobody used it for too long. */
async function endOnARecord(page: Page) {
    await signIn(page, ONE);
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.goto(RECORD);
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    expect(await kept(page), 'nothing is kept while the session lives').toBeNull();
    const { origin } = new URL(page.url());
    await endSession(page);
    await page.locator('#main').getByRole('link', { name: 'Medication', exact: true }).click();
    await expect(page).toHaveURL(`${origin}/session-expired`);
    expect(await kept(page), 'the page is kept once the session ended').not.toBeNull();
}

const kept = (page: Page) => page.evaluate((key) => sessionStorage.getItem(key), KEY);

/** Changes the entry this tab holds, as time or another script could. */
const change = (page: Page, change: Record<string, unknown>) =>
    page.evaluate(
        ([key, change]) => {
            const entry = JSON.parse(sessionStorage.getItem(key) ?? '{}') as Record<string, unknown>;
            sessionStorage.setItem(key, JSON.stringify({ ...entry, ...change }));
        },
        [KEY, change] as const,
    );

async function staysOnTheOverview(page: Page) {
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.waitForLoadState('networkidle');
    expect(new URL(page.url()).pathname).toBe('/');
    expect(await kept(page), 'the entry is gone').toBeNull();
}

test('the same user comes back to the page the session ended on', async ({ page }) => {
    const asked: string[] = [];
    await endOnARecord(page);
    page.on('request', (request) => asked.push(request.url()));
    await signIn(page, ONE);
    await expect(page).toHaveURL(new RegExp(`${RECORD}$`));
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    expect(await kept(page), 'the entry is used once').toBeNull();
    const around = asked.filter((url) => /\/(?:sign-in|session-expired|login)/.test(url));
    expect(around.length).toBeGreaterThan(0);
    expect(
        around.filter((url) => url.includes('?')),
        'no address of the sign-in names the page',
    ).toEqual([]);
});

test('another user lands on the overview, and leaves nothing for the first', async ({ page }) => {
    await endOnARecord(page);
    await signIn(page, TWO);
    await staysOnTheOverview(page);
});

test('a foreign address in the storage leads nowhere', async ({ page }) => {
    await endOnARecord(page);
    await change(page, { page: '//elsewhere.example/' });
    await signIn(page, ONE);
    await staysOnTheOverview(page);
});

test('an old entry leads nowhere', async ({ page }) => {
    await endOnARecord(page);
    await change(page, { ended: Date.now() - 16 * 60 * 1000 });
    await signIn(page, ONE);
    await staysOnTheOverview(page);
});
