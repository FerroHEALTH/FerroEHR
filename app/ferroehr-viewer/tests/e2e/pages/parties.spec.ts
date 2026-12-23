// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the party list', async ({ page }) => {
    await page.goto('/parties');
    await expect(page.getByRole('heading', { level: 1, name: 'Parties' })).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toBeVisible();
    await expect(page.getByText('Healthcare provider').filter({ visible: true })).toBeVisible();
    await expect(page.getByText('1,206 parties')).toBeVisible();
    await capture(page, 'parties');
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
    await page.getByRole('button', { name: 'Kind' }).click();
    await page.getByRole('option', { name: 'Group' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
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

test('the records a group cares for', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('link', { name: 'Care', exact: true }).click();
    await expect(page).toHaveURL(/\/parties\/1f00aa00-0000-4000-8000-000000000002\/care$/);
    await expect(page.getByRole('link', { name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('SYN-4821')).toHaveCount(0);
    // Nine persons are members today; the ended membership and an organisation's are none.
    await expect(page.getByText('9', { exact: true }).filter({ visible: true })).toHaveCount(4);
    await capture(page, 'party-care');
});

test('the records a person cares for', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003/care');
    await expect(page.getByText('9 members').filter({ visible: true })).toHaveCount(4);
    await expect(page.getByText('This party itself').filter({ visible: true })).toHaveCount(1);
    await capture(page, 'person-care');
});

test("the changes a group's members committed", async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('link', { name: 'Contributions', exact: true }).click();
    await expect(page.getByText(/^Changes to compositions that this party/)).toBeVisible();
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002/contributions?from=2026-12-14&to=2026-12-20');
    await expect(page.getByRole('link', { name: 'Vital signs, version 1' })).toBeVisible();
    await expect(page.getByRole('link', { name: /^Admission note.*version 3$/ })).toBeVisible();
    // Four of members of today; the change of a former member is not theirs.
    await expect(page.getByRole('table').getByRole('row')).toHaveCount(5);
    await expect(page.getByText('A former member')).toHaveCount(0);
    await capture(page, 'party-contributions');
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002/contributions?from=2026-11-01&to=2026-11-02');
    await expect(page.getByText(/^No change to a composition you may read on/)).toBeVisible();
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

test('a name in several parts is locked on the edit form', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003/edit');
    await expect(page.getByRole('heading', { level: 1, name: 'Edit Dr Pat Example' })).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Name', exact: true })).toBeDisabled();
    await expect(
        page.getByText('This party holds it in a form this page cannot change, so it stays as it is.'),
    ).toBeVisible();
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
