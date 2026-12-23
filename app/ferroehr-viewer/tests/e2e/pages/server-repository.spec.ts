// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the repository names its identity and contents', async ({ page }) => {
    await page.goto('/server/repository');
    await expect(page.getByText('cdr.example.org', { exact: true })).toBeVisible();
    await expect(page.getByText('1,204,880')).toBeVisible();
    await capture(page, 'server-repository');
});

test('the repository dumps to a location on the CDR after a confirmation', async ({ page }) => {
    await page.goto('/server/repository');
    await page.getByRole('button', { name: 'Dump…' }).click();
    await expect(page.getByRole('alertdialog', { name: 'Dump the repository?' })).toBeVisible();
    await page.getByLabel('Location on the CDR').fill('/srv/ferroehr/dump-2026-12-23');
    await capture(page, 'repository-dump', { fullPage: false });
    await page.getByRole('button', { name: 'Dump repository', exact: true }).click();
    await expect(page.getByText('The CDR dumped every EHR and party to /srv/ferroehr/dump-2026-12-23.')).toBeVisible();
});

test('a load names each EHR the CDR left out', async ({ page }) => {
    await page.goto('/server/repository');
    await page.getByRole('button', { name: 'Load…' }).click();
    await page.getByLabel('Location on the CDR').fill('/srv/ferroehr/dump-2026-12-23');
    await page.getByRole('button', { name: 'Load archive', exact: true }).click();
    await expect(page.getByText('Left out: 2.')).toBeVisible();
    await expect(page.getByText('an EHR with this id already exists')).toBeVisible();
    await capture(page, 'repository-load');
});
