// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { randomUUID } from 'node:crypto';

import { expect, test } from '@playwright/test';

import { BRANCHED } from '../branched';
import { capture } from '../capture';
import { IMAGES } from '../images';
import { choose } from '../pick';

test('a composition read by template path', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('link', { name: 'Vital signs' }).first().click();
    await expect(page.getByRole('heading', { level: 2, name: 'Vital signs' })).toBeVisible();
    await expect(page.getByText('Rate', { exact: true })).toBeVisible();
    await expect(page.getByText('96 /min')).toBeVisible();
    await expect(page.getByText('37.2 Cel')).toBeVisible();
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

test('an image is asked for when it is opened, and one that is lost says so', async ({ page }) => {
    const asked: string[] = [];
    page.on('request', (request) => {
        if (request.url().endsWith('/image')) asked.push(request.url());
    });
    await page.goto(`/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/${IMAGES}`);
    const missing = page.getByText('Image missing');
    // The one the version was stored without says it before anybody opens it.
    await expect(missing).toHaveCount(1);
    const open = page.getByRole('button', { name: 'Show image' });
    await expect(open).toHaveCount(4);
    // The address in the store stands in the document alone.
    await expect(page.getByText('s3://')).toHaveCount(0);
    expect(asked).toHaveLength(0);
    await open.first().click();
    await expect(page.getByRole('img', { name: 'Chest, front view' })).toBeVisible();
    await expect(open).toHaveCount(3);
    await open.first().click();
    await expect(missing).toHaveCount(2);
    await open.first().click();
    await expect(page.getByText('This image cannot be shown here.')).toHaveCount(1);
    await expect(open).toHaveCount(1);
    expect(asked).toHaveLength(3);
    await capture(page, 'composition-images');
});

test('the versions of a composition', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/versions',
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
    await choose(page.getByRole('option', { name: 'Example vital signs.v1' }));
    await page.getByRole('button', { name: 'Body temperature', exact: true }).click();
    await expect(page.getByText('OBSERVATION.body_temperature.v2')).toBeVisible();
    await expect(page.getByRole('combobox', { name: 'Setting' })).toContainText('Pick a setting');
    await expect(page.getByText('Dr. Synthetic Clinician-Example van den Voorbeeldenberg')).toBeVisible();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await capture(page, 'composition-new');
});

test('a new composition is committed and opens', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20vital%20signs.v1',
    );
    await page.getByRole('button', { name: 'Body temperature', exact: true }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('Pick a setting.')).toBeVisible();
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await choose(page.getByRole('option', { name: 'Secondary medical care' }));
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('The CDR committed the composition.')).toBeVisible();
});

test('a composition the template refuses keeps its input', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20vital%20signs.v1',
    );
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await choose(page.getByRole('option', { name: 'Home', exact: true }));
    await page.getByRole('button', { name: 'Body temperature', exact: true }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('999');
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('1 value was refused. Nothing is saved.')).toBeVisible();
    await expect(page.getByText('What it does not allow stands at: Body temperature.')).toBeVisible();
    const temperature = page.getByRole('textbox', { name: /^Temperature/ });
    await expect(temperature).toHaveValue('999');
    await expect(temperature).toHaveAttribute('aria-invalid', 'true');
    await capture(page, 'composition-new-refused');
});

test('an element takes one kind of value at a time', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/new?template=Example%20prescription.v1',
    );
    await page.getByRole('button', { name: 'Medication order', exact: true }).click();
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
    await expect(page.getByText('The template does not allow the stored value [ft_i].')).toBeVisible();
    await expect(page.getByRole('combobox', { name: 'Status of Weight' })).toContainText('~ about');
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.9');
    await page
        .getByRole('textbox', { name: 'Reason for the change' })
        .fill('Temperature was entered in the wrong field');
    await capture(page, 'composition-edit');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    await expect(page.getByText('The CDR saved the new version of the composition.')).toBeVisible();
});

test('a draft stays a draft until somebody completes it', async ({ page }) => {
    const edit = (version: number) =>
        `/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/5d0c7a2e-9f31-4e68-b2a7-c4d1e8f60a35::example.cdr::${version}/edit`;
    const state = page.getByRole('combobox', { name: 'State of the new version' });
    const save = async (version: number) => {
        await page.getByRole('textbox', { name: 'Reason for the change' }).fill('Read the thermometer again');
        await page.getByRole('button', { name: `Save version ${version}` }).click();
        await expect(page.getByText('The CDR saved the new version of the composition.')).toBeVisible();
    };
    await page.goto(edit(2));
    await expect(state).toContainText('Incomplete (draft)');
    await expect(page.getByText('The version you edit is: Incomplete (draft).')).toBeVisible();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.9');
    await capture(page, 'composition-edit-draft');
    await save(3);
    await page.goto(edit(3));
    await expect(state).toContainText('Incomplete (draft)');
    await state.click();
    await choose(page.getByRole('option', { name: 'Complete', exact: true }));
    await save(4);
    await page.goto(edit(4));
    await expect(page.getByText('The version you edit is: Complete.')).toBeVisible();
});

test('an inactive version asks for the state of the next one', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/6e1d8b3f-0a42-4f79-83b8-d5e2f9a71b46::example.cdr::2/edit',
    );
    await expect(page.getByRole('combobox', { name: 'State of the new version' })).toContainText('Pick a state');
    await page.getByRole('textbox', { name: 'Reason for the change' }).fill('Back in use');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    await expect(page.getByText('Pick the state of the new version.')).toBeVisible();
    await capture(page, 'composition-edit-inactive');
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
    await choose(page.getByRole('option', { name: '< less than' }));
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
    await expect(page.getByText('Will be saved without this value. Pulse itself stays.')).toBeVisible();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('');
    await expect(page.getByText('This value is required, so it cannot be left empty.')).toBeVisible();
    await capture(page, 'composition-edit-cleared');
});

test('a number keeps the decimals it is typed with, as far as the template takes them', async ({ page }) => {
    await page.goto(
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2/edit',
    );
    const temperature = page.getByRole('textbox', { name: /^Temperature/ });
    await temperature.fill('37');
    await expect(page.getByText(/^The template expects 1 decimal/)).toBeVisible();
    await temperature.fill('37.25');
    await expect(page.getByText(/^The template expects 1 decimal/)).toBeHidden();
    await page.getByRole('textbox', { name: 'Reason for the change' }).fill('Read the thermometer again');
    await page.getByRole('button', { name: 'Save version 3' }).click();
    // The list above the form names it, and the field itself does.
    await expect(page.getByRole('link', { name: 'Body temperature › Temperature' })).toBeVisible();
    await expect(page.getByText('The template takes at most 1 decimal.', { exact: true })).toBeVisible();
    await expect(temperature).toHaveValue('37.25');
    await capture(page, 'composition-edit-decimals');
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

test('a composition received from another system opens, is compared and can be edited', async ({ page }) => {
    const received =
        '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::records.example-hospital-north.org::2';
    await page.goto(received);
    await expect(page.getByRole('heading', { level: 2, name: 'Vital signs' })).toBeVisible();
    const origin = page.getByRole('note').filter({ hasText: 'Received from records.example-hospital-north.org' });
    await expect(origin).toContainText('Committed there 18 Dec 2026');
    await expect(origin).toContainText('Dr Maximiliane-Charlotte van den Bergh-Oosterhuis');
    await expect(origin).toContainText('Stored here 20 Dec 2026');
    await capture(page, 'composition-received');
    await page.goto(`${received}/versions`);
    await expect(page.getByRole('heading', { level: 2, name: 'Changes from v1 to v2' })).toBeVisible();
    await expect(page.getByText('Committer there')).toBeVisible();
    await capture(page, 'composition-received-versions');
    await page.goto(`${received}/edit`);
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toBeVisible();
});

test('a change made here to a received composition is found from the version received later', async ({ page }) => {
    const branched = `/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions/${BRANCHED}`;
    await page.goto(`${branched}::records.example-hospital-north.org::2`);
    await expect(page.getByText('A change made to an earlier version may be missing here.')).toBeVisible();
    await capture(page, 'composition-left-out');
    await page.getByRole('link', { name: 'Open v1.1.1' }).click();
    await expect(page).toHaveURL(new RegExp(`${BRANCHED}::example\\.cdr::1\\.1\\.1$`));
    await page.getByRole('link', { name: 'Versions', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Changes from v1 to v1.1.1' })).toBeVisible();
    await capture(page, 'composition-branch-versions');
});
