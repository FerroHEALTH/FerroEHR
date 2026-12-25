// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose, pick } from '../pick';

test('the patient list', async ({ page }) => {
    await page.goto('/');
    await page.getByRole('link', { name: 'Find a patient' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Patients' })).toBeVisible();
    await expect(page.getByText('Jordan Sample')).toBeVisible();
    await expect(page.getByText('No demographics')).toBeVisible();
    await expect(page.getByText('Records under a restriction of processing', { exact: false })).toBeVisible();
    await capture(page, 'patients');
});

test('a patient search', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('searchbox', { name: 'Name, birth date, subject id or EHR id' }).fill('robin');
    await page
        .getByRole('search', { name: 'Name, birth date, subject id or EHR id' })
        .getByRole('button', { name: 'Search', exact: true })
        .click();
    await expect(page.getByText('Robin Example')).toBeVisible();
    await expect(page.getByText('Jordan Sample')).toHaveCount(0);
    await capture(page, 'patients-search');
});

test('the patient list narrowed to the records that need attention', async ({ page }) => {
    await page.goto('/patients');
    await pick(page, 'Status', 'Needs attention');
    await expect(page.getByText('Not queryable').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Jordan Sample')).toHaveCount(0);
    await capture(page, 'patients-attention');
});

test('an archived patient is marked in the list, and can be left out', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('searchbox', { name: 'Name, birth date, subject id or EHR id' }).fill('quinn');
    await page
        .getByRole('search', { name: 'Name, birth date, subject id or EHR id' })
        .getByRole('button', { name: 'Search', exact: true })
        .click();
    await expect(page.getByText('Quinn Archive')).toBeVisible();
    await expect(page.getByText('Archived', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Person archived').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'patients-archived');
    await page.getByRole('button', { name: 'Status' }).click();
    await choose(page.getByRole('option', { name: 'Not archived' }));
    await page.keyboard.press('Escape');
    await expect(page.getByText('No patient matches this search.')).toBeVisible();
    await expect(page.getByText('Quinn Archive')).toHaveCount(0);
});

test('a revealed subject id', async ({ page }) => {
    await page.goto('/patients');
    await page
        .getByRole('button', { name: /Reveal/ })
        .first()
        .click();
    await expect(page.getByText('SYN-000-4821')).toBeVisible();
    await capture(page, 'patients-reveal', { fullPage: false });
});

test('the new EHR form', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'New EHR' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'New EHR' })).toBeVisible();
    await page.getByRole('textbox', { name: 'Subject namespace' }).fill('example.mrn');
    await capture(page, 'new-ehr');
});

test('a new EHR is created and its record opens', async ({ page }) => {
    await page.goto('/patients/new');
    await page.getByRole('textbox', { name: 'Subject namespace' }).fill('example.mrn');
    await page.getByRole('textbox', { name: 'Subject id' }).fill('SYN-000-9001');
    await page.getByRole('button', { name: 'Create EHR' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('The CDR created the EHR.')).toBeVisible();
});

test('a subject without its namespace is refused on the form', async ({ page }) => {
    await page.goto('/patients/new');
    await page.getByRole('textbox', { name: 'Subject id' }).fill('SYN-000-9001');
    await page.getByRole('button', { name: 'Create EHR' }).click();
    await expect(page.getByText('Give both the subject namespace and the subject id, or neither.')).toBeVisible();
    await capture(page, 'new-ehr-refused');
});

test('a record is deleted after its id is typed', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('button', { name: 'More actions' }).click();
    await choose(page.getByRole('menuitem', { name: 'Delete EHR…' }));
    await expect(page.getByRole('alertdialog', { name: 'Delete this EHR?' })).toBeVisible();
    await expect(page.getByText(/removes the EHR and all 214 compositions/)).toBeVisible();
    await expect(page.getByText('Type the first 8 characters of the EHR id:')).toBeVisible();
    await page.getByRole('alertdialog').getByRole('textbox').fill('7d2f9a1c');
    await capture(page, 'delete-ehr', { fullPage: false });
    await page.getByRole('button', { name: 'Delete EHR', exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Patients' })).toBeVisible();
    await expect(page.getByText('The CDR deleted the EHR.')).toBeVisible();
});

test('a record whose patient has no name here says so and shows the subject id', async ({ page }) => {
    await page.goto('/patients/3e7a9c52-6d18-4b0f-a2c4-9f5b1e8d7063');
    await expect(page.getByRole('heading', { level: 1, name: 'Name not known here' })).toBeVisible();
    await expect(page.getByText(/^This CDR shows no personal details of the subject/)).toBeVisible();
    await expect(page.getByText('example.pseudonym /')).toBeVisible();
    await expect(page.getByText('7063').first()).toBeVisible();
    await capture(page, 'record-nameless');
});

const UNTOLD = [
    ['5b1d7e34-2c90-4a6e-8f13-c7d0a94e2615', 'Several names held here', 'record-several-names'],
    ['9c4f0a28-71be-4d53-b6a9-02e8d5f71b37', 'Name held in parts', 'record-name-parts'],
] as const;

for (const [ehr, title, screen] of UNTOLD) {
    test(`a record whose patient's name cannot be told says why: ${screen}`, async ({ page }) => {
        await page.goto(`/patients/${ehr}`);
        await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible();
        await expect(page.getByText(/^This CDR holds .* Check the subject id\.$/)).toBeVisible();
        await expect(page.getByText(ehr.slice(-4)).first()).toBeVisible();
        await capture(page, screen);
    });
}
