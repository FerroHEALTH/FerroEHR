// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the care relationships of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Care', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Ward 4 nursing team' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Consultant' })).toHaveCount(0);
    await capture(page, 'record-care');
    // The states are judged on the day the invented relationships are dated around.
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care?at=2026-12-18');
    await page.getByRole('switch', { name: 'Ended ones too' }).click();
    await expect(page.getByText('Ended', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    // It ended on 10 December, and the policy's fourteen days still give access.
    await expect(page.getByText(/^Ended, access until .*24/).filter({ visible: true })).toHaveCount(1);
    await expect(page.getByText('No valid period').filter({ visible: true })).toHaveCount(1);
    await expect(page.getByText('example.episodes / E-2026-118').filter({ visible: true })).toBeVisible();
    await capture(page, 'record-care-ended');
});

test('a care relationship is added', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care');
    await page.getByRole('button', { name: 'Add a care relationship' }).click();
    const sheet = page.getByRole('dialog', { name: 'Add a care relationship' });
    await sheet.getByRole('button', { name: 'Add relationship' }).click();
    await expect(sheet.getByText('Choose a carer.')).toBeVisible();
    await expect(sheet.getByText('Choose a provider.')).toBeVisible();
    await sheet.getByRole('searchbox', { name: 'Carer' }).fill('Pat');
    await sheet.getByRole('searchbox', { name: 'Carer' }).press('Enter');
    await sheet.getByRole('list', { name: 'Carer' }).getByRole('button').first().click();
    await sheet.getByRole('combobox', { name: 'Care role' }).click();
    await page.getByRole('option', { name: 'consultant · CON' }).click();
    await sheet.getByRole('searchbox', { name: 'Provider' }).fill('Acme');
    await sheet.getByRole('searchbox', { name: 'Provider' }).press('Enter');
    await sheet.getByRole('list', { name: 'Provider' }).getByRole('button').first().click();
    await expect(sheet.getByText(/^Choose a /)).toHaveCount(0);
    await capture(page, 'record-care-add');
    await sheet.getByRole('button', { name: 'Add relationship' }).click();
    await expect(page.getByText('The CDR added the care relationship.')).toBeVisible();
    await expect(sheet).toHaveCount(0);
});

test('a form refused in one tab shows its errors on its own page', async ({ page, context }) => {
    const care = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care';
    await page.goto(care);
    const other = await context.newPage();
    await other.goto('/preferences');
    await page.getByRole('button', { name: 'Add a care relationship' }).click();
    const sheet = page.getByRole('dialog', { name: 'Add a care relationship' });
    await sheet.getByRole('button', { name: 'Add relationship' }).click();
    await expect(sheet.getByText('Choose a carer.')).toBeVisible();
    await expect(page).toHaveURL(new RegExp(`${care}$`));
    await expect(other).toHaveURL(/\/preferences$/);
});

for (const [answer, says] of [
    [
        {
            roles: [],
            set: 'http://terminology.hl7.org/ValueSet/v3-ParticipationType',
            failure: { kind: 'refused', status: 404 },
        },
        /An administrator loads the value set http:\/\/terminology\.hl7\.org\/ValueSet\/v3-ParticipationType there\./,
    ],
    [{ roles: [], set: null, failure: { kind: 'unreachable', status: null } }, /The care roles could not be read/],
] as const) {
    test(`care roles that are not listed are said at the field: ${answer.failure.kind}`, async ({ page }) => {
        await page.route('**/care-roles', (route) => route.fulfill({ json: answer }));
        await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care');
        await page.getByRole('button', { name: 'Add a care relationship' }).click();
        const sheet = page.getByRole('dialog', { name: 'Add a care relationship' });
        await expect(sheet.getByText(says)).toBeVisible();
        if (answer.set) await capture(page, 'record-care-add-no-roles');
        await sheet.getByRole('combobox', { name: 'Care role' }).click();
        await expect(page.getByRole('option')).toHaveText(['Participation · PART']);
    });
}
