// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { IN_DOUBT_EHR, UNDONE_EHR } from '../apart';
import { ARCHIVED_EHR, ARCHIVED_UNLISTED_EHR } from '../archived';
import { capture } from '../capture';

/** The pages of a record whose lists AQL answers, each with what it heads. */
const LISTS = ['', '/problems', '/medication', '/results', '/compositions'];

test('no page of an archived record says that the CDR returned nothing', async ({ page }) => {
    for (const list of LISTS) {
        await page.goto(`/patients/${ARCHIVED_EHR}${list}`);
        await expect(page.getByText(/^This record is archived since /)).toBeVisible();
        await expect(page.getByText('This record is archived. Its content is not shown.').first()).toBeVisible();
        const header = page.locator('#main');
        await expect(header.getByText('Archived', { exact: true }).first()).toBeVisible();
        await expect(header.getByText('Queryable', { exact: true })).toHaveCount(0);
        await expect(page.getByText(/The CDR returned no/)).toHaveCount(0);
        await expect(page.getByText('All 0', { exact: true })).toHaveCount(0);
        await expect(page.getByText('0 compositions', { exact: true })).toHaveCount(0);
        if (list === '') await capture(page, 'archived-record');
    }
});

test('an archived composition without its name is not called foreign or gone', async ({ page }) => {
    await page.goto(`/patients/${ARCHIVED_EHR}/directory?folder=0.0`);
    await expect(page.getByText(/^This record is archived since /)).toBeVisible();
    await expect(
        page
            .getByText(/No name, since this record is archived/)
            .filter({ visible: true })
            .first(),
    ).toBeVisible();
    await expect(page.getByText(/Not a composition of this record/)).toHaveCount(0);
    await capture(page, 'archived-directory');
    await page.goto(`/patients/${ARCHIVED_EHR}/legal-marks`);
    await expect(
        page
            .getByText(/No name, since this record is archived/)
            .filter({ visible: true })
            .first(),
    ).toBeVisible();
    // Each is told from the others by its id, and the question before a release names it.
    await expect(
        page.getByText('2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e').filter({ visible: true }).first(),
    ).toBeVisible();
    await expect(page.getByText(/This record is archived, so its compositions are not listed/)).toBeVisible();
    await capture(page, 'archived-legal-marks');
    await page.getByRole('button', { name: 'Release…' }).click();
    const release = page.getByRole('alertdialog', { name: 'Release the composition to the person' });
    await expect(release.getByText('2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e')).toBeVisible();
    await expect(release.getByRole('link', { name: 'Open the composition' })).toBeVisible();
    await capture(page, 'archived-legal-marks-release', { fullPage: false });
});

test('every reader of a record learns that it is archived', async ({ page }) => {
    for (const list of [...LISTS, '/status']) {
        await page.goto(`/patients/${ARCHIVED_UNLISTED_EHR}${list}`);
        await expect(page.getByText(/^This record is archived since /)).toBeVisible();
        await expect(page.getByText('ferroehr archive restore-ehrs')).toBeVisible();
        await expect(page.getByText(/The CDR returned no/)).toHaveCount(0);
        if (list === '') await capture(page, 'archived-record-unlisted');
    }
});

test('every page of a record that was joined with another says so', async ({ page }) => {
    for (const list of [...LISTS, '/status']) {
        await page.goto(`/patients/${UNDONE_EHR}${list}`);
        await expect(page.getByRole('heading', { level: 1, name: 'Sasha Joined' })).toBeVisible();
        await expect(page.getByText(/^This record was joined with another patient's until /)).toBeVisible();
        await expect(page.getByText(/^Documents from that time may belong to someone else\./)).toBeVisible();
        if (list === '') await capture(page, 'record-undone-merge');
    }
});

test('every page of a record whose patient has another one in doubt says so', async ({ page }) => {
    for (const list of [...LISTS, '/status']) {
        await page.goto(`/patients/${IN_DOUBT_EHR}${list}`);
        await expect(page.getByRole('heading', { level: 1, name: 'Robin Doubt' })).toBeVisible();
        await expect(
            page.getByText(/^Documents can be missing here, or be another patient's \(known since /),
        ).toBeVisible();
        await expect(page.getByText(/^This patient can have documents in another record\. /)).toBeVisible();
        if (list === '') await capture(page, 'record-in-doubt');
    }
});
