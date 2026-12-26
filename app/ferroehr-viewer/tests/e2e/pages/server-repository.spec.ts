// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the repository names its identity and contents', async ({ page }) => {
    await page.goto('/server/repository');
    await expect(page.getByText('cdr.example.org', { exact: true })).toBeVisible();
    // The EHRs, the compositions and the parties, each its own read of the CDR.
    for (const count of ['12,408', '486,213', '1,206'])
        await expect(page.getByText(count, { exact: true })).toBeVisible();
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

test('a dump says how far it is until the CDR is done', async ({ page, request }, info) => {
    const location = `/srv/ferroehr/held-${info.project.name}-${info.retry}`;
    await page.goto('/server/repository');
    // The capture waits for an idle network, which the held answer keeps from coming.
    await page.waitForLoadState('networkidle');
    await page.getByRole('button', { name: 'Dump…' }).click();
    await page.getByLabel('Location on the CDR').fill(location);
    await page.getByRole('button', { name: 'Dump repository', exact: true }).click();
    await expect(page.getByText('EHRs done: 1,200 of 4,096. Parties done: 0.')).toBeVisible();
    await capture(page, 'repository-dump-at-work', { fullPage: false });
    const finished = await request.post('http://127.0.0.1:18080/stub/finish', {
        headers: { 'content-type': 'text/plain' },
        data: location,
    });
    expect(finished.status()).toBe(204);
    await expect(page.getByText(`The CDR dumped every EHR and party to ${location}.`)).toBeVisible();
});

test('a load names each EHR the CDR left out', async ({ page }) => {
    await page.goto('/server/repository');
    await page.getByRole('button', { name: 'Load…' }).click();
    await page.getByLabel('Location on the CDR').fill('/srv/ferroehr/dump-2026-12-23');
    await page.getByRole('button', { name: 'Load archive', exact: true }).click();
    await expect(page.getByText('Left out: 2.')).toBeVisible();
    await expect(page.getByText('an EHR with this id already exists')).toBeVisible();
    await expect(
        page.getByText('Loaded, but naming a party that neither the archive nor this repository holds: 1.'),
    ).toBeVisible();
    await capture(page, 'repository-load');
});
