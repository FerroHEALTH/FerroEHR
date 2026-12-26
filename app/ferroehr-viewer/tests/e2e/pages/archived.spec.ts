// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { ARCHIVED_EHR, ARCHIVED_UNLISTED_EHR } from '../archived';
import { capture } from '../capture';

/** The pages of a record whose lists AQL answers, each with what it heads. */
const LISTS = ['', '/problems', '/medication', '/results', '/compositions'];

test('no page of an archived record says that the CDR returned nothing', async ({ page }) => {
    for (const list of LISTS) {
        await page.goto(`/patients/${ARCHIVED_EHR}${list}`);
        await expect(page.getByText(/^This record is archived since /)).toBeVisible();
        await expect(page.getByText('This record is archived. Its content is not shown.').first()).toBeVisible();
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
    await expect(page.getByText('A composition no longer listed')).toHaveCount(0);
    await capture(page, 'archived-legal-marks');
});

test('a user the patient list refuses learns that the record is archived', async ({ page }) => {
    for (const list of [...LISTS, '/status']) {
        await page.goto(`/patients/${ARCHIVED_UNLISTED_EHR}${list}`);
        await expect(page.getByText(/^This record is archived since /)).toBeVisible();
        await expect(page.getByText('ferroehr archive restore-ehrs')).toBeVisible();
        await expect(page.getByText(/The CDR returned no/)).toHaveCount(0);
        if (list === '') await capture(page, 'archived-record-unlisted');
    }
});
