// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { randomUUID } from 'node:crypto';

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { pick } from '../pick';

test('a composition read by template path', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('link', { name: 'Vital signs' }).first().click();
    await expect(page.getByRole('heading', { level: 2, name: 'Vital signs' })).toBeVisible();
    await expect(page.getByText('Rate', { exact: true })).toBeVisible();
    await expect(page.getByText('96 /min')).toBeVisible();
    await expect(page.getByText('37.2 °C')).toBeVisible();
    await capture(page, 'composition');
    await page.getByRole('tab', { name: 'Document' }).click();
    await page.getByRole('radio', { name: 'XML' }).click();
    await expect(page.getByText('archetype_node_id="openEHR-EHR-COMPOSITION.encounter.v1"')).toBeVisible();
    await capture(page, 'composition-document');
});

test('an entry says whose it is, what its value sums up and whether it was done', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/5b6c7d8e-4f5a-4b6c-9d0e-2f3a4b5c6d7e::example.cdr::1',
    );
    await expect(page.getByText('About foetus (Foetus 1), not the patient').first()).toBeVisible();
    await expect(page.getByText('Mean over 24 hours', { exact: true })).toBeVisible();
    await expect(page.getByText('Cancelled', { exact: true }).first()).toBeVisible();
    await expect(page.getByText('Medication course cancelled')).toBeVisible();
    await capture(page, 'composition-entries');
});

test('the versions of a composition', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1/versions?version=2',
    );
    await expect(page.getByRole('heading', { level: 2, name: 'Changes from v1 to v2' })).toBeVisible();
    await expect(page.getByText('1 added, 1 removed')).toBeVisible();
    await capture(page, 'composition-versions');
});

test('the new composition form', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('link', { name: 'New composition' }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'New composition' })).toBeVisible();
    await page.getByRole('combobox', { name: 'Template' }).click();
    await pick(page.getByRole('option', { name: 'Example vital signs.v1' }));
    await expect(page.getByText('OBSERVATION.body_temperature.v2')).toBeVisible();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await capture(page, 'composition-new');
});

test('a new composition is committed and opens', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20vital%20signs.v1',
    );
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('The CDR committed the composition.')).toBeVisible();
});

test('a composition the template refuses keeps its input', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20vital%20signs.v1',
    );
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('999');
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('The template refuses the composition: check the fields against it.')).toBeVisible();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('999');
    await capture(page, 'composition-new-refused');
});

test('an element takes one kind of value at a time', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20prescription.v1',
    );
    const rate = page.getByRole('textbox', { name: /^Infusion administration rate \(number with unit\)/ }).first();
    const text = page.getByRole('textbox', { name: /^Infusion administration rate \(text\)/ }).first();
    await expect(text).toBeVisible();
    await rate.fill('7.5');
    await expect(text).toBeHidden();
    await expect(
        page.getByText('This element has a value of another kind. Clear that one to fill this one.').first(),
    ).toBeVisible();
    // The line stands below the field, so the picture has it in the middle.
    await page
        .getByText('This element has a value of another kind.')
        .first()
        .evaluate((line) => line.scrollIntoView({ block: 'center' }));
    await capture(page, 'composition-new-one-kind', { fullPage: false });
    await rate.fill('');
    await expect(text).toBeVisible();
});

test('a composition edited as a new version', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2',
    );
    await page.getByRole('link', { name: 'Edit as a new version' }).click();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('37.2');
    await expect(page.getByText('A new value drops: normal status.')).toBeVisible();
    await expect(page.getByText('1 more stored value is not shown here. It stays as it is.')).toBeVisible();
    await expect(page.getByText('The stored value is not in the list of the template.')).toBeVisible();
    await expect(page.getByRole('combobox', { name: 'Status of Weight' })).toContainText('~ about');
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.9');
    await page
        .getByRole('textbox', { name: 'Reason for the change' })
        .fill('Temperature was entered in the wrong field');
    await capture(page, 'composition-edit');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    await expect(page.getByText('The CDR saved the new version of the composition.')).toBeVisible();
});

test.describe('in Dutch', () => {
    test.use({ locale: 'nl-NL' });

    test('a number is shown and typed with a decimal comma', async ({ page }) => {
        await page.goto(
            '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/edit',
        );
        const temperature = page.getByRole('textbox', { name: /^Temperature/ });
        await expect(temperature).toHaveValue('37,2');
        await temperature.fill('37.9');
        await page.getByRole('textbox', { name: 'Reden van de wijziging' }).fill('Verkeerd afgelezen');
        await page.getByRole('button', { name: 'Versie 3 opslaan' }).click();
        await expect(page.getByText(/^Vul een getal in zoals 1234,5/)).toBeVisible();
        await expect(temperature).toHaveValue('37.9');
        await capture(page, 'composition-edit-decimal-comma');
    });
});

test('a value stored as less than 5 stays so through a save that changes nothing', async ({ page }) => {
    // A composition of its own, so no other journey saves a version of it.
    const edit = (version: number) =>
        `/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/${object}::example.cdr::${version}/edit`;
    const object = randomUUID();
    const status = page.getByRole('combobox', { name: 'Status of Weight' });
    const weight = page.getByRole('textbox', { name: /^Weight/ });
    const reason = page.getByRole('textbox', { name: 'Reason for the change' });
    await page.goto(edit(2));
    await weight.fill('5');
    await status.click();
    await pick(page.getByRole('option', { name: '< less than' }));
    await reason.fill('Below what the scale reads');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    await expect(page.getByText('The CDR saved the new version of the composition.')).toBeVisible();
    await page.goto(edit(3));
    await expect(status).toContainText('< less than');
    await expect(weight).toHaveValue('5');
    await reason.fill('Nothing changed');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page.getByText('The CDR saved the new version of the composition.')).toBeVisible();
    await page.goto(edit(4));
    await expect(status).toContainText('< less than');
    await expect(weight).toHaveValue('5');
});

test('a cleared value says what goes and what stays', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/edit',
    );
    // The pulse has the first of two rates on the page.
    await page.getByRole('textbox', { name: /^Rate/ }).first().fill('');
    await expect(
        page.getByText('Will be saved without this value. Pulse itself stays. Also goes: precision.'),
    ).toBeVisible();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('');
    await expect(page.getByText('This value is required, so it cannot be left empty.')).toBeVisible();
    await capture(page, 'composition-edit-cleared');
});

test('a newer version keeps the edited input', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/edit',
    );
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('999');
    await page.getByRole('textbox', { name: 'Reason for the change' }).fill('Corrected the reading');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    await expect(page.getByText(/A newer version was saved/)).toBeVisible();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('999');
    await capture(page, 'composition-edit-stale');
});
