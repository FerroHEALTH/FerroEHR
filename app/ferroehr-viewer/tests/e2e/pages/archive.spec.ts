// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { ARCHIVED_EHR, ARCHIVED_UNLISTED_EHR } from '../archived';
import { capture } from '../capture';
import { choose } from '../pick';

/** The pages of a record whose lists AQL answers, each with what it heads. */
const LISTS = ['', '/problems', '/medication', '/results', '/compositions'];

test('a record moves to the archive after a confirmation', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await expect(page.getByText(/This record is archived/)).toHaveCount(0);
    await page.getByRole('button', { name: 'More actions' }).click();
    await expect(page.getByRole('menuitem', { name: 'Restore from archive…' })).toHaveCount(0);
    await choose(page.getByRole('menuitem', { name: 'Archive…', exact: true }));
    await expect(page.getByRole('alertdialog', { name: 'Archive this EHR?' })).toBeVisible();
    await capture(page, 'archive-ehr', { fullPage: false });
    await page.getByRole('button', { name: 'Archive EHR', exact: true }).click();
    await expect(page.getByText('The CDR archived the EHR.')).toBeVisible();
});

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

test('an archived record is restored after a confirmation', async ({ page }) => {
    await page.goto(`/patients/${ARCHIVED_EHR}`);
    await page.getByRole('button', { name: 'More actions' }).click();
    await choose(page.getByRole('menuitem', { name: 'Restore from archive…' }));
    await expect(page.getByRole('alertdialog', { name: 'Restore this EHR?' })).toBeVisible();
    await capture(page, 'restore-ehr', { fullPage: false });
    await page.getByRole('button', { name: 'Restore EHR', exact: true }).click();
    await expect(page.getByText('The CDR restored the EHR from its archive.')).toBeVisible();
});

test('a user the patient list refuses learns that the record is archived', async ({ page }) => {
    for (const list of [...LISTS, '/status']) {
        await page.goto(`/patients/${ARCHIVED_UNLISTED_EHR}${list}`);
        await expect(page.getByText(/^This record is archived since /)).toBeVisible();
        await expect(page.getByText(/An administrator of the CDR can restore it\./)).toBeVisible();
        await expect(page.getByText(/The CDR returned no/)).toHaveCount(0);
        if (list === '') await capture(page, 'archived-record-unlisted');
    }
});

test('a party moves to the archive after a confirmation', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('button', { name: 'More actions' }).click();
    await choose(page.getByRole('menuitem', { name: 'Archive…', exact: true }));
    await expect(page.getByRole('alertdialog', { name: 'Archive this party?' })).toBeVisible();
    await capture(page, 'archive-party', { fullPage: false });
    await page.getByRole('button', { name: 'Archive party', exact: true }).click();
    await expect(page.getByText('The CDR archived the party.')).toBeVisible();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4' })).toBeVisible();
});
