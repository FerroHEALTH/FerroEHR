// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from './capture';
import { choose } from './pick';

test('every page reaches the manufacturer and About', async ({ page }) => {
    await page.goto('/patients');
    await expect(page.getByText(/made by Cadasto B\.V\./)).toBeVisible();
    await page.getByRole('link', { name: 'About', exact: true }).click();
    await expect(page).toHaveURL(/\/help#about$/);
    await expect(page.getByRole('heading', { level: 2, name: 'About' })).toBeVisible();
});

test('the keyboard shortcuts dialog', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone has no keyboard shortcuts');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.keyboard.press('?');
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'shortcuts', { fullPage: false });
});

test('the command menu', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone opens no command menu from the keyboard');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.keyboard.press('ControlOrMeta+k');
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'command-menu', { fullPage: false });
});

test('the user menu', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone holds the user menu in its menu sheet');
    await page.goto('/');
    await page.getByRole('button', { name: /Sam Example/ }).click();
    await expect(page.getByRole('menu')).toBeVisible();
    await capture(page, 'user-menu', { fullPage: false });
});

test('the product switcher', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone holds the switcher in its menu sheet');
    await page.goto('/');
    await page
        .getByRole('button', { name: /FerroEHR/ })
        .first()
        .click();
    await expect(page.getByRole('menu')).toBeVisible();
    await capture(page, 'switcher', { fullPage: false });
});

test('the phone menu', async ({ page }, info) => {
    test.skip(info.project.name !== 'phone', 'only a phone draws the menu sheet');
    await page.goto('/');
    await page.getByRole('button', { name: 'Open the menu' }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'phone-menu', { fullPage: false });
});

test('the not-found page', async ({ page }) => {
    await page.goto('/no-such-page');
    await capture(page, 'not-found');
});

/**
 * Answers `/` with the error page for `status`, drawn in the signed-in frame: a refusal
 * without a role and a CDR that is down are not the stub's to give, so the page object the server sent is rewritten to
 * the `Error` component the framework renders for an aborted request.
 */
async function errorPage(page: Page, status: number) {
    await page.route('**/', async (route) => {
        const answer = await route.fetch();
        const html = await answer.text();
        const drawn = html.replace(
            /(<script data-page="app" type="application\/json">)([\s\S]*?)(<\/script>)/,
            (_whole, open: string, json: string, close: string) => {
                const object = JSON.parse(json) as { component: string; props: Record<string, unknown> };
                object.component = 'Error';
                object.props.error = { status, message: '' };
                return `${open}${JSON.stringify(object).replaceAll('<', '\\u003c').replaceAll('/', '\\/')}${close}`;
            },
        );
        await route.fulfill({ response: answer, body: drawn });
    });
    await page.goto('/');
}

test('the forbidden page', async ({ page }) => {
    await errorPage(page, 403);
    await expect(page.getByRole('heading', { name: 'You do not have access to this page' })).toBeVisible();
    await capture(page, 'forbidden');
});

test('the unavailable page', async ({ page }) => {
    await errorPage(page, 503);
    await expect(page.getByRole('heading', { name: 'The CDR is not available' })).toBeVisible();
    await capture(page, 'unavailable');
});

test.describe('another CDR account', () => {
    test.use({ storageState: { cookies: [], origins: [] } });

    /** Signs in with the CDR account `user`, which the stub CDR answers in its own way. */
    async function signIn(page: Page, user: string) {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill(user);
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    }

    test('the overview of an empty CDR', async ({ page }) => {
        await signIn(page, 'synthetic-empty');
        await expect(page.getByText('The CDR holds no stored query.')).toBeVisible();
        await capture(page, 'empty');
    });

    test('a page the role does not reach names the role it needs', async ({ page }) => {
        await signIn(page, 'synthetic-no-role');
        const answer = await page.goto('/retention');
        expect(answer?.status()).toBe(403);
        await expect(page.getByRole('heading', { name: 'You do not have access to this page' })).toBeVisible();
        await expect(page.getByText('Role needed')).toBeVisible();
        await expect(page.getByText('Records administrator')).toBeVisible();
        await expect(page.getByText('CLINICIAN')).toBeVisible();
        await expect(page.getByRole('link', { name: 'Get help' })).toHaveAttribute('href', '/help');
        await capture(page, 'no-access');
    });

    test('the overview lists every read the CDR refused', async ({ page }) => {
        await signIn(page, 'synthetic-refused');
        await expect(page.getByText('Needs attention').filter({ visible: true }).first()).toBeVisible();
        await capture(page, 'attention');
    });
});

test('a page of a closed sidebar group opens the group and marks its own entry', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone opens no command menu from the keyboard');
    await page.goto('/patients');
    const sidebar = page.locator('[data-slot=sidebar]');
    const grants = sidebar.getByRole('link', { name: 'Roles and grants' });
    await expect(sidebar.getByRole('button', { name: 'Access policy' })).toBeVisible();
    await expect(grants).toBeHidden();
    await page.keyboard.press('ControlOrMeta+k');
    await choose(page.getByRole('dialog').getByRole('option', { name: 'Roles and grants' }));
    await expect(page).toHaveURL(/\/access-policy\/grants$/);
    await expect(grants).toBeVisible();
    await expect(grants).toHaveAttribute('aria-current', 'page');
});

test('a visit names the page it leaves', async ({ page }) => {
    await page.goto('/preferences');
    const visit = page.waitForRequest((request) => new URL(request.url()).pathname === '/help');
    await page.getByRole('link', { name: 'About', exact: true }).click();
    expect((await visit).headers()['console-page']).toBe('/preferences');
});

test('no response is stored by a cache', async ({ page }) => {
    const answer = await page.goto('/');
    expect(answer?.headers()['cache-control']).toBe('no-store');
});

test('a built file is kept by the browser, by the hash in its name', async ({ page }) => {
    const built = /\/build\/assets\/app-[^/]+\.js$/;
    const script = page.waitForResponse((answer) => built.test(new URL(answer.url()).pathname));
    await page.goto('/');
    expect((await script).headers()['cache-control']).toBe('public, max-age=31536000, immutable');
});

test('every script runs by its nonce', async ({ page }) => {
    const answer = await page.goto('/');
    const policy = answer?.headers()['content-security-policy'] ?? '';
    expect(policy).toContain("script-src 'nonce-");
    expect(policy).not.toContain("'unsafe-eval'");
});

test.describe('signed out', () => {
    test.use({ storageState: { cookies: [], origins: [] } });

    test('the sign-in page offers FerroSMART and a CDR account', async ({ page }) => {
        await page.goto('/sign-in');
        await expect(page.getByText('Continue with FerroSMART').first()).toBeVisible();
        await capture(page, 'sign-in');
    });

    test('the hosted sandbox shows its demo account, ready to copy', async ({ page, context }, info) => {
        const sandbox = 'http://127.0.0.1:8010';
        await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: sandbox });
        // The width of a common laptop window; the phone keeps its own.
        if (info.project.name !== 'phone') await page.setViewportSize({ width: 1508, height: 900 });
        await page.goto(`${sandbox}/sign-in`);
        await expect(
            page.getByText('Demo data only. Wiped at midnight UTC and filled again within the hour.'),
        ).toBeVisible();
        await expect(page.getByRole('link', { name: 'API reference' })).toHaveAttribute(
            'href',
            'https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui',
        );
        await expect(page.getByRole('link', { name: 'Documentation' })).toHaveAttribute(
            'href',
            'https://ferroehr.eu/docs/latest/',
        );
        await capture(page, 'sign-in-demo');
        for (const name of ['Copy username', 'Copy password']) {
            await page.evaluate(() => navigator.clipboard.writeText(''));
            await page.getByRole('button', { name }).click();
            await expect.poll(() => page.evaluate(() => navigator.clipboard.readText()), name).toBe('ferroehr');
        }
        const announced = page.locator('[data-sonner-toast][data-front="true"]');
        await expect(announced).toContainText('Copied');
        await expect(announced, 'the announcement has faded in').toHaveCSS('opacity', '1');
        await capture(page, 'sign-in-demo-copied', { fullPage: false });
        if (info.project.name === 'phone') {
            await page.emulateMedia({ colorScheme: 'dark' });
            await page.reload();
            await capture(page, 'sign-in-demo-dark');
        }
    });

    test('a CDR account signs in', async ({ page }) => {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill('synthetic-user');
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    });

    test('an account that may not use the viewer is told so', async ({ page }) => {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill('synthetic-representative');
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByText('The CDR accepted this account, but it may not use this viewer.')).toBeVisible();
        await capture(page, 'sign-in-forbidden');
    });

    test.describe('in Dutch', () => {
        test.use({ locale: 'nl-NL' });

        test('an account that may not use the viewer is told so', async ({ page }) => {
            await page.goto('/sign-in');
            await page.getByLabel('Gebruikersnaam').fill('synthetic-representative');
            await page.getByLabel('Wachtwoord').fill('synthetic-password');
            await page.getByRole('button', { name: /Aanmelden/ }).click();
            await expect(
                page.getByText('Het CDR accepteerde dit account, maar het mag deze viewer niet gebruiken.'),
            ).toBeVisible();
            await capture(page, 'sign-in-forbidden-nl');
        });
    });

    test('a stopped sign-in says why', async ({ page }) => {
        await page.goto('/auth/callback?code=synthetic-code&state=synthetic-state');
        await capture(page, 'sign-in-stopped');
    });

    test('the session-expired page', async ({ page }) => {
        await page.goto('/session-expired');
        await capture(page, 'session-expired');
    });

    test('the signed-out page', async ({ page }) => {
        await page.goto('/signed-out');
        await capture(page, 'signed-out');
    });

    test('a guest is sent to the sign-in page', async ({ page }) => {
        await page.goto('/');
        await expect(page).toHaveURL(/\/sign-in$/);
    });
});
