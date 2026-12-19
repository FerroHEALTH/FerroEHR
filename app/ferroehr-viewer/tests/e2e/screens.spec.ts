// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from './capture';

test('the dashboard reads the CDR', async ({ page }) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
    await expect(page.getByText('12,408').first()).toBeVisible();
    await expect(page.getByText('CDR up').first()).toBeVisible();
    await expect(page.getByText('org.example.vitals').first()).toBeVisible();
    await capture(page, 'dashboard');
});

test('the preferences page', async ({ page }) => {
    await page.goto('/preferences');
    await expect(page.getByRole('heading', { level: 1, name: 'Preferences' })).toBeVisible();
    await capture(page, 'preferences');
});

test('the help page states the build and the CDR', async ({ page }) => {
    await page.goto('/help');
    await expect(page.getByText('laravel-rust')).toBeVisible();
    await expect(page.getByText('FerroEHR 6.0.0, ITS-REST 1.1.0').first()).toBeVisible();
    await capture(page, 'help');
});

test('the keyboard shortcuts dialog', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone has no keyboard shortcuts');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
    await page.keyboard.press('?');
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'shortcuts', { fullPage: false });
});

test('the command menu', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone opens no command menu from the keyboard');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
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
    await page.getByRole('button', { name: /FerroEHR/ }).first().click();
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

test('a saved preference is confirmed', async ({ page }) => {
    await page.goto('/preferences');
    await page.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your preferences are saved in this browser.')).toBeVisible();
    await capture(page, 'toast', { fullPage: false });
});

test('the not-found page', async ({ page }) => {
    await page.goto('/no-such-page');
    await capture(page, 'not-found');
});

test('no response is stored by a cache', async ({ page }) => {
    const answer = await page.goto('/');
    expect(answer?.headers()['cache-control']).toBe('no-store');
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

    test('a CDR account signs in', async ({ page }) => {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill('synthetic-user');
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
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
