// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { PSEUDONYM_EHR, TWIN_EHRS } from '../apart';
import { ARCHIVED_UNLISTED_EHR } from '../archived';
import { capture } from '../capture';

const [NEWER, OLDER] = TWIN_EHRS;

/** The pages of a record whose lists AQL answers, each with the name of its picture. */
const LISTS: [string, string][] = [
    ['', 'summary'],
    ['/problems', 'problems'],
    ['/medication', 'medication'],
    ['/results', 'results'],
    ['/compositions', 'compositions'],
];

test('every page of a record says that the patient has another one, and opens it', async ({ page }) => {
    for (const [list, name] of [...LISTS, ['/directory', ''], ['/status', ''], ['/care', '']]) {
        await page.goto(`/patients/${OLDER}${list}`);
        await expect(page.getByText('This patient has another record')).toBeVisible();
        if (name) await capture(page, `other-record-${name}`);
    }
    await page.goto(`/patients/${OLDER}`);
    // An empty list of allergies does not read as a patient without one.
    await expect(page.getByText(/The other record may hold some\.$/).first()).toBeVisible();
    await page.getByRole('link', { name: 'Open the record of 3 Nov 2026 (6a0f3c81…)' }).click();
    await expect(page).toHaveURL(new RegExp(`/patients/${NEWER}$`));
    await expect(page.getByRole('link', { name: 'Open the record of 21 May 2024 (b7e4d215…)' })).toBeVisible();
});

test('an archived other record is named where the CDR tells of it, and the page says so where it does not', async ({
    page,
}) => {
    const untold = page.getByText('is not named here if it is archived');
    await page.goto(`/patients/${PSEUDONYM_EHR}`);
    await expect(page.getByText('This patient has another record')).toBeVisible();
    await expect(untold).toHaveCount(0);
    await capture(page, 'other-record-archived');
    await page.getByRole('link', { name: /^Open the record of 3 Mar 2019/ }).click();
    await expect(page).toHaveURL(new RegExp(`/patients/${ARCHIVED_UNLISTED_EHR}$`));
    await expect(untold).toBeVisible();
});

test('each list says that a change made here may be missing from it', async ({ page }) => {
    for (const [list, name] of LISTS) {
        await page.goto(`/patients/${NEWER}${list}`);
        await expect(page.getByText('A change made to an earlier version may be missing here.')).toBeVisible();
        await capture(page, `left-out-${name}`);
    }
    await page.getByRole('link', { name: /^Open Medication list at discharge .*, v1\.1\.1$/ }).click();
    await expect(page).toHaveURL(/::example\.cdr::1\.1\.1$/);
});
