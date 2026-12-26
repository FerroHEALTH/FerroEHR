// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose, pick } from '../pick';

test('the party list', async ({ page }) => {
    await page.goto('/parties');
    await expect(page.getByRole('heading', { level: 1, name: 'Parties' })).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toBeVisible();
    await expect(page.getByText('Healthcare provider').filter({ visible: true })).toBeVisible();
    await expect(page.getByText('1,206 parties')).toBeVisible();
    await capture(page, 'parties');
});

test('three grants of three logins read as three', async ({ page }) => {
    await page.goto('/parties');
    await pick(page, 'Kind', 'Role');
    const list = page.locator('#main');
    await expect(list.getByRole('link', { name: 'Sign-in rights' })).toHaveCount(3);
    await expect(list.getByRole('link', { name: 'Sign-in rights' }).first()).toHaveAttribute(
        'href',
        /^\/access-policy\/grants\//,
    );
    await expect(list.getByRole('link', { name: 'Healthcare professional role' })).toHaveCount(3);
    // A holder goes by its own name, and by its login when it has none.
    for (const holder of ['ada', 'bram', 'Cleopatra-Wilhelmina van den Bergh-Oosterhuis Example'])
        await expect(list.getByRole('link', { name: holder, exact: true })).toHaveCount(2);
    await expect(list.getByText('hold_scopes')).toHaveCount(0);
    await capture(page, 'parties-grants');
});

test('a person without a name says so and shows its login', async ({ page }) => {
    await page.goto('/parties');
    await pick(page, 'Kind', 'Person');
    const list = page.locator('#main');
    await expect(list.getByRole('link', { name: 'No name of its own' })).toHaveCount(2);
    await expect(list.getByText('ada', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(list.getByText('SYN-BIG-2210')).toHaveCount(0);
    await capture(page, 'parties-persons');
});

test('a party search', async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('searchbox', { name: 'Search by name or identifier' }).fill('example');
    await page
        .getByRole('search', { name: 'Search by name or identifier' })
        .getByRole('button', { name: 'Search', exact: true })
        .click();
    await expect(page.getByText('Dr Pat Example')).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toHaveCount(0);
    await capture(page, 'parties-search');
});

test('the party list narrowed to one kind', async ({ page }) => {
    await page.goto('/parties');
    await pick(page, 'Kind', 'Group');
    await expect(page.getByText('Ward 4')).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toHaveCount(0);
});

test("a person's revealed identifier", async ({ page }) => {
    await page.goto('/parties');
    await page
        .getByRole('button', { name: /Reveal/ })
        .first()
        .click();
    await expect(page.getByText('SYN-BIG-2210')).toBeVisible();
    await capture(page, 'parties-reveal', { fullPage: false });
});

test("a party's relationships", async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('link', { name: 'Ward 4' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4' })).toBeVisible();
    // A party opens on its details, so no patient is read before the tab that names one.
    await expect(page.getByText('Building B, floor 4')).toBeVisible();
    await page.getByRole('link', { name: 'Relationships' }).click();
    await expect(page).toHaveURL(/\/relationships$/);
    // Four the ward holds, three others hold with it and three stored on their own.
    await expect(page.getByRole('table').getByRole('row')).toHaveCount(11);
    // A coded membership, which the CDR stores on its own, stands beside those the parties hold.
    await expect(page.getByText('Member of', { exact: true }).filter({ visible: true })).toHaveCount(3);
    await expect(page.getByRole('cell', { name: /\d{4} to open/ }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Dr Pat Example' }).first()).toBeVisible();
    await capture(page, 'party');
});

test("a party's details", async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await expect(page.getByText('Building B, floor 4')).toBeVisible();
    await expect(page.getByText('v3')).toBeVisible();
    await capture(page, 'party-details');
});

test('a person', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003');
    await expect(page.getByRole('heading', { level: 1, name: 'Dr Pat Example' })).toBeVisible();
    await expect(page.getByText('SYN-BIG-2210')).toHaveCount(0);
    await page.getByRole('link', { name: 'Relationships' }).click();
    await expect(page.getByRole('link', { name: 'Ward 4' }).first()).toBeVisible();
    await expect(page.getByText('Member of', { exact: true }).filter({ visible: true })).toHaveCount(1);
    await capture(page, 'person');
});

test('a login person without a name on its own page', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000021');
    await expect(page.getByRole('heading', { level: 1, name: 'No name of its own' })).toBeVisible();
    await expect(page.getByText('Healthcare professional', { exact: true })).toBeVisible();
    await expect(page.getByText('ada', { exact: true }).first()).toBeVisible();
    await capture(page, 'person-login');
});

test('a grant on its own page names its holder', async ({ page }) => {
    await page.goto('/parties/2a00bb00-0000-4000-8000-000000000033');
    await expect(page.getByRole('heading', { level: 1, name: 'Sign-in rights' })).toBeVisible();
    await expect(
        page.getByRole('link', { name: 'Cleopatra-Wilhelmina van den Bergh-Oosterhuis Example' }),
    ).toBeVisible();
    await expect(page.getByRole('link', { name: 'What it allows' })).toBeVisible();
    await capture(page, 'party-grant');
});

test('a name in several parts is locked on the edit form', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003/edit');
    await expect(page.getByRole('heading', { level: 1, name: 'Edit Dr Pat Example' })).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Name', exact: true })).toBeDisabled();
    await expect(
        page.getByText('This party holds it in a form this page cannot change, so it stays as it is.'),
    ).toBeVisible();
    await expect(page.getByText('The version you edit is: Incomplete (draft).')).toBeVisible();
    await capture(page, 'party-edit-locked');
});

test('a new party', async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('link', { name: 'New party' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'New party' })).toBeVisible();
    await page.getByLabel('Name', { exact: true }).fill('Ward 5');
    await page.getByLabel('Type').fill('Care unit');
    await page.getByLabel('Identifier namespace').fill('acme.unit');
    await page.getByLabel('Identifier', { exact: true }).fill('W5');
    await page.getByRole('searchbox', { name: 'Part of' }).fill('Acme');
    await page.getByRole('searchbox', { name: 'Part of' }).press('Enter');
    await page.getByRole('list', { name: 'Part of' }).getByRole('button').first().click();
    await expect(page.getByRole('status').filter({ hasText: 'Acme Hospital' })).toBeVisible();
    await capture(page, 'party-new');
    await page.getByRole('button', { name: 'Create party' }).click();
    await expect(page).toHaveURL(/\/parties\/1f00aa00-0000-4000-8000-000000000002$/);
});

test('editing a party', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('link', { name: 'Edit' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Edit Ward 4' })).toBeVisible();
    await expect(page.getByLabel('Type')).toHaveValue('Care unit');
    await expect(page.getByRole('status').filter({ hasText: 'Acme Hospital' })).toBeVisible();
    await page.getByRole('searchbox', { name: 'Part of' }).fill('City');
    await page.getByRole('searchbox', { name: 'Part of' }).press('Enter');
    await expect(page.getByRole('list', { name: 'Part of' }).getByRole('button').first()).toBeVisible();
    await capture(page, 'party-edit');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page).toHaveURL(/\/parties\/1f00aa00-0000-4000-8000-000000000002$/);
});

test('a binding key another person holds is refused in the dialog', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003');
    await page.getByRole('button', { name: 'More actions' }).click();
    await choose(page.getByRole('menuitem', { name: 'Change binding key…' }));
    await expect(page.getByRole('alertdialog', { name: 'Change the binding key?' })).toBeVisible();
    await page.getByLabel('Issuer', { exact: true }).fill('https://login.example/tenant');
    await page.getByLabel('Id at the issuer').fill('SYN-LOGIN-7731');
    await page.getByRole('button', { name: 'Change key', exact: true }).click();
    await expect(page.getByText(/the new key belongs to someone else/)).toBeVisible();
    await capture(page, 'party-binding-key', { fullPage: false });
});
