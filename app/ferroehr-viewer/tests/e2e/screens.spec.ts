// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { randomUUID } from 'node:crypto';

import { expect, test, type Page } from '@playwright/test';

import { capture } from './capture';

test('the overview reads the CDR', async ({ page }, info) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await expect(page.getByText('12,408').filter({ visible: true }).first()).toBeVisible();
    // The top bar's status pill is left out of a phone's top bar; the status card holds it there.
    if (info.project.name !== 'phone') {
        await expect(page.getByText('CDR up').filter({ visible: true }).first()).toBeVisible();
    }
    await expect(page.getByText('The CDR', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('org.example.vitals').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Nothing needs attention.')).toBeVisible();
    await expect(
        page.getByRole('alert').filter({ hasText: '2 production safeguards are open.' }),
        'the sandbox band',
    ).toBeVisible();
    await capture(page, 'overview');
});

test('the patient list', async ({ page }) => {
    await page.goto('/');
    await page.getByRole('link', { name: 'Find a patient' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Patients' })).toBeVisible();
    await expect(page.getByText('Jordan Sample')).toBeVisible();
    await expect(page.getByText('No demographics')).toBeVisible();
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
    await page.getByRole('button', { name: 'Status' }).click();
    await page.getByRole('option', { name: 'Needs attention' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByText('Not queryable').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Jordan Sample')).toHaveCount(0);
    await capture(page, 'patients-attention');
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

test('the EHR Extract import', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Import EHR Extract' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Import EHR Extract' })).toBeVisible();
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract-missing.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"EXTRACT","template":"Invented.Absent.v1"}'),
    });
    await capture(page, 'import-extract');
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Checked before import' })).toBeVisible();
    await expect(page.getByText('2 of 4 passed')).toBeVisible();
    await expect(page.getByText('Invented.Absent.v1 missing')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 compositions' })).toBeDisabled();
    await capture(page, 'import-check-failed');
    await page.getByLabel('EHR Extract file').setInputFiles({
        name: 'extract.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"_type":"EXTRACT"}'),
    });
    await expect(page.getByText('The file changed. Check it again before the import.')).toBeVisible();
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('4 of 4 passed')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Import 3 compositions' })).toBeEnabled();
    await capture(page, 'import-check');
    await page.getByRole('button', { name: 'Import 3 compositions' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('The CDR imported the EHR Extract.')).toBeVisible();
});

test('the summary of a record', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Jordan Sample' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('Community-acquired pneumonia')).toBeVisible();
    await expect(page.getByText('Amoxicillin 500 mg')).toBeVisible();
    await expect(page.getByText('3 active, 5 resolved')).toBeVisible();
    await expect(page.getByText('4 active', { exact: true })).toBeVisible();
    await expect(page.getByText('NEWS2 score 5', { exact: false })).toBeVisible();
    await expect(page.getByText('38.6', { exact: true })).toBeVisible();
    await expect(page.getByText('Your view is logged')).toBeVisible();
    await capture(page, 'record-summary');
});

test('the problems of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'All 8 problems of this record' }).click();
    await expect(page.getByRole('link', { name: 'Essential hypertension' })).toBeVisible();
    await expect(page.getByText('Appendicitis')).toBeHidden();
    await capture(page, 'record-problems');
    await page.getByRole('tab', { name: /Resolved/ }).click();
    await expect(page.getByRole('link', { name: 'Appendicitis' })).toBeVisible();
    await capture(page, 'record-problems-resolved');
});

test('the medication of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Medication', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Enoxaparin 40 mg' })).toBeVisible();
    await expect(page.getByText('Stopped', { exact: true }).filter({ visible: true })).toBeVisible();
    await capture(page, 'record-medication');
});

test('the laboratory results of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Results', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'C-reactive protein' })).toBeVisible();
    await expect(page.getByText('reference range 0 to 10', { exact: false })).toBeVisible();
    await capture(page, 'record-results');
    await page.getByRole('button', { name: /Potassium/ }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Potassium' })).toBeVisible();
    await capture(page, 'record-results-potassium');
});

test('the compositions of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'All 214 compositions of this record' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('example.lab_report.v3').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('214 compositions')).toBeVisible();
    await capture(page, 'record-compositions');
});

test('the compositions of a record narrowed by a template', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('button', { name: 'Template' }).click();
    await page.getByRole('option', { name: 'example.vital_signs.v2' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: /Template/ })).toHaveText(/Template\s*1/);
    await expect(page.getByRole('link', { name: 'Vital signs' }).first()).toBeVisible();
    await capture(page, 'record-compositions-narrowed');
});

test('a composition read by template path', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions');
    await page.getByRole('link', { name: 'Vital signs' }).first().click();
    await expect(page.getByRole('heading', { level: 2, name: 'Vital signs' })).toBeVisible();
    await expect(page.getByText('Rate', { exact: true })).toBeVisible();
    await expect(page.getByText('96 /min')).toBeVisible();
    await capture(page, 'composition');
    await page.getByRole('tab', { name: 'Document' }).click();
    await page.getByRole('radio', { name: 'XML' }).click();
    await expect(page.getByText('archetype_node_id="openEHR-EHR-COMPOSITION.encounter.v1"')).toBeVisible();
    await capture(page, 'composition-document');
});

test('the legal marks of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/legal-marks');
    await expect(page.getByRole('heading', { name: 'Restriction of processing' })).toBeVisible();
    await expect(page.getByText('Accuracy contested by the person')).toBeVisible();
    await expect(page.getByText('Stands', { exact: true })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Laboratory results' })).toBeVisible();
    await capture(page, 'record-legal-marks');
    await page.getByRole('button', { name: 'Place a restriction' }).click();
    const restrict = page.getByRole('alertdialog', { name: 'Place a restriction of processing' });
    await restrict.getByLabel('Covers').click();
    await page.getByRole('option', { name: /^Admission note/ }).click();
    await expect(page.getByRole('listbox')).toBeHidden();
    await restrict.getByLabel('Ground').click();
    await page.getByRole('option', { name: 'Accuracy contested by the person' }).click();
    await expect(page.getByRole('listbox')).toBeHidden();
    await restrict.getByLabel('Note').fill('Contested at the desk');
    await restrict.getByLabel('Ground').hover();
    await capture(page, 'record-legal-marks-restrict', { fullPage: false });
    await restrict.getByRole('button', { name: 'Place restriction' }).click();
    await expect(page.getByText('The CDR placed the restriction.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Hold a composition' }).click();
    const hold = page.getByRole('alertdialog', { name: 'Hold a composition from the person' });
    await hold.getByLabel('Composition').click();
    await page.getByRole('option', { name: /^Laboratory results/ }).click();
    await expect(page.getByRole('listbox')).toBeHidden();
    await hold.getByLabel('Basis').fill('Result to be discussed in person');
    await hold.getByLabel('Until').fill('2026-12-21');
    await capture(page, 'record-legal-marks-hold', { fullPage: false });
    await hold.getByRole('button', { name: 'Hold composition' }).click();
    await expect(page.getByText('The CDR holds the composition from the person.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Record an objection' }).click();
    await page.getByRole('button', { name: 'Record objection' }).click();
    await expect(page.getByText('The CDR recorded the objection.')).toBeVisible();
    await expect(page.getByRole('alertdialog')).toBeHidden();
    await page.getByRole('button', { name: 'Release…' }).click();
    await page.getByRole('button', { name: 'Release composition' }).click();
    await expect(page.getByText('The CDR released the composition to the person.')).toBeVisible();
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
    await page.getByRole('option', { name: 'Example vital signs.v1' }).click();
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
    await rate.scrollIntoViewIfNeeded();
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
    await page.getByRole('option', { name: '< less than' }).click();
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
    await expect(page.getByText(/Someone saved a newer version/)).toBeVisible();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('999');
    await capture(page, 'composition-edit-stale');
});

test('the status of a record and its versions', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Status', exact: true }).click();
    await expect(page.getByText('Queryable set to yes')).toBeVisible();
    await expect(page.getByText('example.cdr', { exact: true }).filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'record-status');
});

test('a new version of the status is saved from the sheet', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('button', { name: 'Edit status' }).click();
    await expect(page.getByRole('dialog', { name: 'Edit EHR status' })).toBeVisible();
    await expect(page.getByText('Saves as version 4, replacing version 3.')).toBeVisible();
    await page.getByLabel('Reason for the change').fill('Data repair finished, record back in queries.');
    await capture(page, 'record-status-edit', { fullPage: false });
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByText('The CDR saved the new version of the EHR status.')).toBeVisible();
    await expect(page.getByRole('dialog')).toBeHidden();
    await capture(page, 'record-status-saved', { fullPage: false });
});

test('the contributions of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Contributions', exact: true }).click();
    await expect(page.getByText('Last 30 days: 10 contributions')).toBeVisible();
    await expect(page.getByText('EHR status', { exact: true })).toBeVisible();
    await capture(page, 'record-contributions');
    await page.getByRole('button', { name: 'Change type' }).click();
    await page.getByRole('option', { name: /Amendment/ }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
    await expect(page.getByRole('cell', { name: 'Dr Pat Example' })).toHaveCount(1);
    await capture(page, 'record-contributions-narrowed');
});

test('the access settings of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Access', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Mental health notes hidden' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Restriction on mental health notes' })).toBeVisible();
    await capture(page, 'record-access');
});

test('new access settings are committed with a note', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access');
    await page.getByRole('link', { name: 'Edit settings' }).click();
    await expect(page.getByRole('heading', { name: 'Commit new access settings' })).toBeVisible();
    await page.getByRole('button', { name: 'Remove directive 2' }).click();
    await page.getByRole('button', { name: 'Add a directive' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add a directive' });
    await dialog.getByLabel('Name').fill('Share everything with the GP');
    await dialog.getByRole('button', { name: 'Add', exact: true }).click();
    await page.getByLabel('Note').fill('Patient asked on the phone to share everything with the GP.');
    await capture(page, 'record-access-edit');
    await page.getByRole('button', { name: 'Commit version 3' }).click();
    await expect(page.getByText('The CDR saved the new version of the access settings.')).toBeVisible();
});

test('the tags of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Tags', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'research-consent' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'EHR status v3' })).toBeVisible();
    await capture(page, 'record-tags');
    await page.getByPlaceholder('Filter by key or value').fill('lab');
    await expect(page.getByRole('cell', { name: 'source' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'review' })).toHaveCount(0);
    await capture(page, 'record-tags-filtered');
});

test('a tag is set on a composition from the dialog', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/tags');
    await page.getByRole('button', { name: 'Set a tag' }).click();
    const dialog = page.getByRole('dialog', { name: 'Set a tag' });
    await expect(dialog).toBeVisible();
    await dialog.getByLabel('Key', { exact: true }).fill('follow-up');
    await dialog.getByLabel('Value', { exact: true }).fill('cardiology');
    await capture(page, 'record-tags-set', { fullPage: false });
    await page.getByRole('button', { name: 'Set tag', exact: true }).click();
    await expect(page.getByText('The CDR set the tag.')).toBeVisible();
    await capture(page, 'record-tags-saved', { fullPage: false });
});

test('a tag is removed after its removal is confirmed', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/tags');
    await page.getByRole('button', { name: 'Row actions' }).first().click();
    await page.getByRole('menuitem', { name: 'Remove tag' }).click();
    await expect(page.getByRole('alertdialog', { name: 'Remove the tag review?' })).toBeVisible();
    await capture(page, 'record-tags-remove', { fullPage: false });
    await page.getByRole('button', { name: 'Remove', exact: true }).click();
    await expect(page.getByText('The CDR removed the tag.')).toBeVisible();
});

test('the access log of a record and one entry', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions');
    await page.getByRole('link', { name: 'Access log', exact: true }).click();
    await expect(page.getByText('7 accesses, last 30 days')).toBeVisible();
    await expect(page.getByText('Dr Alex Mock').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'record-access-log');
    await page.getByRole('switch', { name: 'Include the person’s own reads' }).click();
    await expect(page.getByText('8 accesses, last 30 days')).toBeVisible();
    await page.getByRole('button', { name: 'Outcome' }).click();
    await page.getByRole('option', { name: /Refused/ }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByText('1 access, last 30 days')).toBeVisible();
    await capture(page, 'record-access-log-narrowed');
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access-log');
    await page
        .getByRole('link', { name: /^Open the entry recorded/ })
        .first()
        .click();
    await expect(page.getByRole('heading', { name: /^Read by Dr Pat Example/ })).toBeVisible();
    await expect(page.getByText('example-epd')).toBeVisible();
    await capture(page, 'record-access-log-entry');
});

test('the directory of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Directory', exact: true }).click();
    await page.getByRole('textbox', { name: 'Show one folder by path' }).fill('/Episodes/Admission 16 Dec 2026');
    await page.getByRole('button', { name: 'Show', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Admission note' })).toBeVisible();
    await expect(page).toHaveURL(/folder=0\.0$/);
    await capture(page, 'record-directory');
    await page.getByRole('button', { name: 'Restore…' }).first().click();
    await expect(page.getByRole('alertdialog', { name: 'Restore version 2?' })).toHaveCSS('opacity', '1');
    await capture(page, 'record-directory-restore');
    await page.getByRole('button', { name: 'Restore', exact: true }).click();
    await expect(page.getByText('The CDR saved the older version as a new one.')).toBeVisible();
});

test('the directory of a record is edited', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/directory');
    await page.getByRole('link', { name: 'Edit the directory' }).click();
    const names = page.getByRole('textbox', { name: 'Folder name' });
    await expect(names).toHaveCount(4);
    await page.getByRole('button', { name: 'Move this folder: Correspondence', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Move up' }).click();
    await expect(names.first()).toHaveValue('Correspondence');
    await page.getByRole('button', { name: 'Add a top folder' }).click();
    await page.getByRole('textbox', { name: 'Reason' }).fill('Added a folder for the research consent forms.');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page.getByText('Name this folder.')).toBeVisible();
    await names.last().fill('Research consent');
    await expect(page.getByText('Name this folder.')).toHaveCount(0);
    await capture(page, 'record-directory-edit');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page.getByText('The CDR saved the new version of the directory.')).toBeVisible();
});

test('the care relationships of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status');
    await page.getByRole('link', { name: 'Care', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Ward 4 nursing team' })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'Consultant' })).toHaveCount(0);
    await capture(page, 'record-care');
    await page.getByRole('switch', { name: 'Ended ones too' }).click();
    await expect(page.getByText('Ended', { exact: true })).toBeVisible();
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

test('a record is deleted after its id is typed', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Delete EHR…' }).click();
    await expect(page.getByRole('alertdialog', { name: 'Delete this EHR?' })).toBeVisible();
    await expect(page.getByText('Type the first 8 characters of the EHR id:')).toBeVisible();
    await page.getByRole('alertdialog').getByRole('textbox').fill('7d2f9a1c');
    await capture(page, 'delete-ehr', { fullPage: false });
    await page.getByRole('button', { name: 'Delete EHR', exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Patients' })).toBeVisible();
    await expect(page.getByText('The CDR deleted the EHR.')).toBeVisible();
});

test('the stored queries', async ({ page }) => {
    await page.goto('/queries/stored');
    await expect(page.getByRole('heading', { level: 1, name: 'Stored queries' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'latest_blood_pressure', exact: true })).toBeVisible();
    await expect(page.getByText('4 stored queries in 3 namespaces')).toBeVisible();
    await capture(page, 'stored-queries');
});

test('a stored query version is deleted after its version is typed', async ({ page }) => {
    await page.goto('/queries/stored');
    await page.getByRole('button', { name: 'Row actions' }).nth(2).click();
    await page.getByRole('menuitem', { name: 'Delete this version…' }).click();
    await expect(
        page.getByRole('alertdialog', { name: 'Delete org.example.vitals::latest_blood_pressure 1.1.0?' }),
    ).toBeVisible();
    await page.getByRole('alertdialog').getByRole('textbox').fill('1.1.0');
    await capture(page, 'delete-query-version', { fullPage: false });
    await page.getByRole('button', { name: 'Delete version', exact: true }).click();
    await expect(page.getByText('The CDR deleted the stored query version.')).toBeVisible();
});

test('a stored query and its definition', async ({ page }) => {
    await page.goto('/queries/stored');
    await page.getByRole('link', { name: 'latest_blood_pressure', exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'latest_blood_pressure' })).toBeVisible();
    await expect(page.getByText('AQL, version 1.1.0')).toBeVisible();
    await capture(page, 'stored-query');
});

test('a stored query runs with its parameters', async ({ page }) => {
    await page.goto('/queries/stored/org.example.vitals::latest_blood_pressure/run');
    await page.getByRole('radio', { name: /Version prefix/ }).click();
    await page.getByRole('textbox', { name: 'Version' }).fill('1.1');
    await page.getByRole('textbox', { name: 'Value of $ehr_id' }).fill('7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('textbox', { name: 'Value of $since' }).fill('2026-11-01');
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: '131' })).toBeVisible();
    await expect(page.getByText('POST /query/org.example.vitals::latest_blood_pressure/1.1')).toBeVisible();
    await capture(page, 'stored-query-run');
});

test('the versions of a stored query compared', async ({ page }) => {
    await page.goto('/queries/stored/org.example.vitals::latest_blood_pressure/versions');
    await expect(page.getByRole('cell', { name: '1.0.0', exact: true })).toBeVisible();
    await expect(page.getByText('+ WHERE c/context/start_time/value >= $since')).toBeVisible();
    await capture(page, 'stored-query-versions');
});

test('a query is built from a template and runs', async ({ page }) => {
    await page.goto('/queries/build');
    await page.getByRole('combobox', { name: 'Template' }).click();
    await page.getByRole('option', { name: 'Example vital signs.v1' }).click();
    await expect(page.getByRole('radio', { name: /Data points/ })).toBeChecked();
    await page.getByRole('combobox', { name: 'Data point' }).first().click();
    await page.getByRole('option', { name: /^Systolic/ }).click();
    await page.getByRole('button', { name: 'Add a condition' }).click();
    await page.getByRole('combobox', { name: 'Data point' }).nth(1).click();
    await page.getByRole('option', { name: /^Systolic/ }).click();
    await page.getByRole('textbox', { name: 'Value', exact: true }).fill('120');
    await expect(
        page.getByText('AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1'),
    ).toBeVisible();
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: '131' })).toBeVisible();
    await capture(page, 'query-build');
});

test('a cohort is counted criterion by criterion', async ({ page }) => {
    await page.goto('/queries/cohort');
    await expect(page.getByText('of 12,408 EHRs')).toBeVisible();
    const add = async (kind: string) => {
        await page.getByRole('button', { name: 'Add a criterion' }).click();
        await page.getByRole('menuitem', { name: kind }).click();
    };
    await add('Problem');
    await page.getByRole('textbox', { name: 'SNOMED CT concept' }).fill('233604007');
    await add('Result');
    await page.getByRole('textbox', { name: 'Analyte' }).fill('CRP');
    await page.getByRole('textbox', { name: 'Above' }).fill('100');
    await page.getByRole('textbox', { name: 'Unit' }).fill('mg/L');
    await add('Age');
    await page.getByRole('button', { name: 'Count', exact: true }).click();
    await expect(page.getByText('CRP above 100 mg/L in the last 30 days', { exact: false })).toBeVisible();
    await expect(page.getByText('412', { exact: true })).toBeVisible();
    await expect(page.getByText('38', { exact: true })).toBeVisible();
    await expect(page.getByText('fewer than 10').first()).toBeVisible();
    await page.getByRole('button', { name: 'Show the AQL' }).click();
    await expect(page.getByRole('region', { name: 'AQL' })).toContainText('COUNT(DISTINCT e/ehr_id/value)');
    await capture(page, 'cohort');
});

test('an AQL query is checked as it is written and runs with its parameters', async ({ page }) => {
    await page.goto('/queries/aql');
    const editor = page.getByRole('textbox', { name: 'AQL', exact: true });
    await editor.fill('SELECT e/ehr_id/value AS ehr\nFORM EHR e');
    await expect(page.getByText('FORM is not expected here.')).toBeVisible();
    await editor.fill(
        [
            'SELECT e/ehr_id/value AS ehr, c/context/start_time/value AS time,',
            '  o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude AS weight',
            'FROM EHR e CONTAINS COMPOSITION c',
            '  CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_weight.v2]',
            'WHERE c/context/start_time/value >= $since',
        ].join('\n'),
    );
    await expect(page.getByText('Valid AQL 1.1. One parameter: $since.')).toBeVisible();
    await page.getByRole('textbox', { name: 'Value of $since' }).fill('2026-11-01');
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: /72\.4/ })).toBeVisible();
    await capture(page, 'query-aql');
});

test('an AQL query is saved to the CDR as a stored query', async ({ page }) => {
    await page.goto('/queries/aql?from=org.example.vitals::latest_blood_pressure');
    await expect(page.getByText('Valid AQL 1.1. 2 parameters: $ehr_id, $since.')).toBeVisible();
    await page.getByRole('button', { name: 'Save to the CDR' }).click();
    const dialog = page.getByRole('dialog', { name: 'Save to the CDR as a stored query' });
    await dialog.getByRole('textbox', { name: 'Namespace', exact: true }).fill('org.example.vitals');
    await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('latest_blood_pressure');
    await dialog.getByRole('textbox', { name: 'Version', exact: true }).fill('1.2.0');
    await expect(dialog.getByText('Saves as org.example.vitals::latest_blood_pressure 1.2.0')).toBeVisible();
    await capture(page, 'save-query', { fullPage: false });
    await dialog.getByRole('button', { name: 'Save query' }).click();
    await expect(page).toHaveURL(/\/queries\/stored\/org\.example\.vitals::latest_blood_pressure$/);
});

test('the preferences page', async ({ page }) => {
    await page.goto('/preferences');
    await expect(page.getByRole('heading', { level: 1, name: 'Preferences' })).toBeVisible();
    await capture(page, 'preferences');
});

test('the help page states the build and the CDR', async ({ page }) => {
    await page.goto('/help');
    await expect(page.getByText('laravel-rust')).toBeVisible();
    await expect(page.getByText('FerroEHR 6.0.0, ITS-REST 1.1.0').first()).toBeVisible();
    await expect(page.getByText('Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands', { exact: true })).toBeVisible();
    await capture(page, 'help');
});

test('every page reaches the manufacturer and About', async ({ page }) => {
    await page.goto('/patients');
    await expect(page.getByText(/made by Cadasto B\.V\./)).toBeVisible();
    await page.getByRole('link', { name: 'About', exact: true }).click();
    await expect(page).toHaveURL(/\/help#about$/);
    await expect(page.getByRole('heading', { level: 2, name: 'About' })).toBeVisible();
});

test('the keyboard shortcuts dialog', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone has no keyboard shortcuts');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.keyboard.press('?');
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'shortcuts', { fullPage: false });
});

test('the command menu', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone opens no command menu from the keyboard');
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await page.keyboard.press('ControlOrMeta+k');
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'command-menu', { fullPage: false });
});

test('the user menu', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone holds the user menu in its menu sheet');
    await page.goto('/');
    await page.getByRole('button', { name: /Sam Example/ }).click();
    await expect(page.getByRole('menu')).toBeVisible();
    await capture(page, 'user-menu', { fullPage: false });
});

test('the product switcher', async ({ page }, info) => {
    test.skip(info.project.name === 'phone', 'a phone holds the switcher in its menu sheet');
    await page.goto('/');
    await page
        .getByRole('button', { name: /FerroEHR/ })
        .first()
        .click();
    await expect(page.getByRole('menu')).toBeVisible();
    await capture(page, 'switcher', { fullPage: false });
});

test('the phone menu', async ({ page }, info) => {
    test.skip(info.project.name !== 'phone', 'only a phone draws the menu sheet');
    await page.goto('/');
    await page.getByRole('button', { name: 'Open the menu' }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
    await capture(page, 'phone-menu', { fullPage: false });
});

test('a saved preference is confirmed', async ({ page }) => {
    await page.goto('/preferences');
    await page.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your preferences are saved in this browser.')).toBeVisible();
    await capture(page, 'toast', { fullPage: false });
});

test('the not-found page', async ({ page }) => {
    await page.goto('/no-such-page');
    await capture(page, 'not-found');
});

/**
 * Answers `/` with the error page for `status`, drawn in the signed-in frame: no route of the
 * viewer answers 403 or 503 for a whole page, so the page object the server sent is rewritten to
 * the `Error` component the framework renders for an aborted request.
 */
async function errorPage(page: Page, status: number) {
    await page.route('**/', async (route) => {
        const answer = await route.fetch();
        const html = await answer.text();
        const drawn = html.replace(
            /(<script data-page="app" type="application\/json">)([\s\S]*?)(<\/script>)/,
            (_whole, open: string, json: string, close: string) => {
                const object = JSON.parse(json) as { component: string; props: Record<string, unknown> };
                object.component = 'Error';
                object.props.error = { status, message: '' };
                return `${open}${JSON.stringify(object).replaceAll('<', '\\u003c').replaceAll('/', '\\/')}${close}`;
            },
        );
        await route.fulfill({ response: answer, body: drawn });
    });
    await page.goto('/');
}

test('the forbidden page', async ({ page }) => {
    await errorPage(page, 403);
    await expect(page.getByRole('heading', { name: 'You do not have access to this page' })).toBeVisible();
    await capture(page, 'forbidden');
});

test('the unavailable page', async ({ page }) => {
    await errorPage(page, 503);
    await expect(page.getByRole('heading', { name: 'The CDR is not available' })).toBeVisible();
    await capture(page, 'unavailable');
});

test.describe('another CDR account', () => {
    test.use({ storageState: { cookies: [], origins: [] } });

    /** Signs in with the CDR account `user`, which the stub CDR answers in its own way. */
    async function signIn(page: Page, user: string) {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill(user);
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    }

    test('the overview of an empty CDR', async ({ page }) => {
        await signIn(page, 'synthetic-empty');
        await expect(page.getByText('The CDR holds no stored query.')).toBeVisible();
        await capture(page, 'empty');
    });

    test('the overview lists every read the CDR refused', async ({ page }) => {
        await signIn(page, 'synthetic-refused');
        await expect(page.getByText('Needs attention').filter({ visible: true }).first()).toBeVisible();
        await capture(page, 'attention');
    });
});

test('a visit names the page it leaves', async ({ page }) => {
    await page.goto('/preferences');
    const visit = page.waitForRequest((request) => new URL(request.url()).pathname === '/help');
    await page.getByRole('link', { name: 'About', exact: true }).click();
    expect((await visit).headers()['x-viewer-page']).toBe('/preferences');
});

test('no response is stored by a cache', async ({ page }) => {
    const answer = await page.goto('/');
    expect(answer?.headers()['cache-control']).toBe('no-store');
});

test('every script runs by its nonce', async ({ page }) => {
    const answer = await page.goto('/');
    const policy = answer?.headers()['content-security-policy'] ?? '';
    expect(policy).toContain("script-src 'nonce-");
    expect(policy).not.toContain("'unsafe-eval'");
});

test.describe('signed out', () => {
    test.use({ storageState: { cookies: [], origins: [] } });

    test('the sign-in page offers FerroSMART and a CDR account', async ({ page }) => {
        await page.goto('/sign-in');
        await expect(page.getByText('Continue with FerroSMART').first()).toBeVisible();
        await capture(page, 'sign-in');
    });

    test('the hosted sandbox shows its demo account, ready to copy', async ({ page, context }, info) => {
        const sandbox = 'http://127.0.0.1:8010';
        await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: sandbox });
        // The width of a common laptop window; the phone keeps its own.
        if (info.project.name !== 'phone') await page.setViewportSize({ width: 1508, height: 900 });
        await page.goto(`${sandbox}/sign-in`);
        await expect(page.getByText('Demo data only, reset every night.')).toBeVisible();
        await expect(page.getByRole('link', { name: 'API reference' })).toHaveAttribute(
            'href',
            'https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui',
        );
        await expect(page.getByRole('link', { name: 'Documentation' })).toHaveAttribute(
            'href',
            'https://ferroehr.eu/docs/latest/',
        );
        await capture(page, 'sign-in-demo');
        for (const name of ['Copy username', 'Copy password']) {
            await page.evaluate(() => navigator.clipboard.writeText(''));
            await page.getByRole('button', { name }).click();
            await expect.poll(() => page.evaluate(() => navigator.clipboard.readText()), name).toBe('ferroehr');
        }
        const announced = page.locator('[data-sonner-toast][data-front="true"]');
        await expect(announced).toContainText('Copied');
        await expect(announced, 'the announcement has faded in').toHaveCSS('opacity', '1');
        await capture(page, 'sign-in-demo-copied', { fullPage: false });
        if (info.project.name === 'phone') {
            await page.emulateMedia({ colorScheme: 'dark' });
            await page.reload();
            await capture(page, 'sign-in-demo-dark');
        }
    });

    test('a CDR account signs in', async ({ page }) => {
        await page.goto('/sign-in');
        await page.getByLabel('Username').fill('synthetic-user');
        await page.getByLabel('Password').fill('synthetic-password');
        await page.getByRole('button', { name: /Sign in/ }).click();
        await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    });

    test('a stopped sign-in says why', async ({ page }) => {
        await page.goto('/auth/callback?code=synthetic-code&state=synthetic-state');
        await capture(page, 'sign-in-stopped');
    });

    test('the session-expired page', async ({ page }) => {
        await page.goto('/session-expired');
        await capture(page, 'session-expired');
    });

    test('the signed-out page', async ({ page }) => {
        await page.goto('/signed-out');
        await capture(page, 'signed-out');
    });

    test('a guest is sent to the sign-in page', async ({ page }) => {
        await page.goto('/');
        await expect(page).toHaveURL(/\/sign-in$/);
    });
});

test('the audit trail', async ({ page }) => {
    await page.goto('/audit');
    await expect(page.getByRole('heading', { level: 1, name: 'Audit trail' })).toBeVisible();
    await expect(page.getByText('Jordan Sample').first()).toBeVisible();
    await expect(page.getByText('svc-ferrotask').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('SYN-000-4821')).toHaveCount(0);
    await expect(page.getByText('Reading the audit trail is itself logged.')).toBeVisible();
    await capture(page, 'audit');
});

test('the audit trail narrowed to its failures', async ({ page }) => {
    await page.goto('/audit');
    await page.getByRole('button', { name: 'Outcome' }).click();
    await page.getByRole('option', { name: 'Failures' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByText('Minor failure').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('svc-ferrotask')).toHaveCount(0);
    await capture(page, 'audit-failures');
});

test('the audit trail narrowed to one principal', async ({ page }) => {
    await page.goto('/audit');
    await page.getByPlaceholder('Principal…').fill('svc-lab-interface');
    await page.getByPlaceholder('Principal…').press('Enter');
    await expect(page).toHaveURL(/principal=svc-lab-interface/);
    await expect(page.getByText('svc-ferrotask')).toHaveCount(0);
    await expect(page.getByText('svc-lab-interface').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'audit-principal');
});

test('the audit trail exported as the FHIR Bundle of the CDR', async ({ page }) => {
    await page.goto('/audit?failures=true');
    const link = page.getByRole('link', { name: 'Export' });
    const href = await link.getAttribute('href');
    expect(href).toMatch(/^\/audit\/export\?.*failures=true/);
    const answer = await page.request.get(href ?? '');
    expect(answer.headers()['content-type']).toBe('application/fhir+json');
    expect(answer.headers()['cache-control']).toBe('no-store');
    expect((await answer.json()).resourceType).toBe('Bundle');
    const downloaded = page.waitForEvent('download');
    await link.click();
    expect((await downloaded).suggestedFilename()).toMatch(/^audit-trail-\d{4}-\d{2}-\d{2}-\d{4}-\d{2}-\d{2}\.json$/);
});

test('retention', async ({ page }) => {
    await page.goto('/retention');
    await expect(page.getByRole('heading', { level: 1, name: 'Retention' })).toBeVisible();
    await expect(page.getByText('WGBO art. 7:454 lid 3 BW, minors').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('30 years').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Robin Example' })).toBeVisible();
    await capture(page, 'retention');
});

test('a record the CDR refuses is its refusal, never an empty record', async ({ page }) => {
    await page.goto('/patients/a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177');
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
    await expect(page.getByText('You have no care relationship with this patient.')).toBeVisible();
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await expect(page.getByText('Robin Example')).toHaveCount(0);
    await capture(page, 'record-refused');
});

test('a record under restriction says so, and offers no way in', async ({ page }) => {
    await page.goto('/patients/5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368');
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
    await expect(page.getByText('Processing of this record is restricted (GDPR Art. 18).')).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Open this record on a justification' })).toHaveCount(0);
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await capture(page, 'record-restricted');
});

test('a list longer than the viewer reads says that the record holds more', async ({ page }) => {
    const note = page.getByRole('note').filter({ hasText: 'Only the newest 200 were read. The record holds more.' });
    await page.goto('/patients/0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034');
    await expect(note).toHaveCount(1);
    await capture(page, 'record-summary-cut');
    await page.goto('/patients/0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034/problems');
    await expect(note).toBeVisible();
    await page.getByRole('tab', { name: 'All 200' }).click();
    await expect(page.getByText('Appendicitis').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'record-problems-cut');
});

test('a refused record opens on a purpose and a reason, and closes again', async ({ page }) => {
    const record = '/patients/a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';
    await page.goto(record);
    await expect(page.getByRole('heading', { level: 2, name: 'Open this record on a justification' })).toBeVisible();
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('Choose a purpose the CDR accepts.')).toBeVisible();
    await expect(page.getByText('Give your reason in 1 to 1,000 characters, on one line.')).toBeVisible();
    await capture(page, 'record-refused-form');
    await page.getByRole('radio', { name: 'Emergency treatment' }).click();
    await page.getByLabel('Your reason').fill('Handover from the emergency department');
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('The access policy did not admit the purpose and the reason you gave.')).toBeVisible();
    await page.getByRole('radio', { name: 'Treatment', exact: true }).click();
    await page.getByLabel('Your reason').fill('Handover from the emergency department');
    await page.getByRole('button', { name: 'Open for 15 minutes' }).click();
    await expect(page.getByText('You opened this record on a reason, until', { exact: false })).toBeVisible();
    await expect(page.getByText('Handover from the emergency department')).toHaveCount(0);
    await expect(page).toHaveURL(new RegExp(`${record}$`));
    await capture(page, 'record-justified');
    await page.getByRole('button', { name: 'End now' }).click();
    await expect(page).toHaveURL(/\/patients$/);
    await expect(page.getByText('You closed the record you opened on a reason.')).toBeVisible();
    await page.goto(record);
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
});

test('a record that is not queryable shows what it holds', async ({ page }) => {
    await page.goto('/patients/f61a7d09-8e2b-4a3c-9d4f-1b6c0e8a5520');
    await expect(page.getByText('Not queryable').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'Allergies and intolerances' })).toBeVisible();
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await capture(page, 'record-not-queryable');
});

test('the party list', async ({ page }) => {
    await page.goto('/parties');
    await expect(page.getByRole('heading', { level: 1, name: 'Parties' })).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toBeVisible();
    await expect(page.getByText('Healthcare provider').filter({ visible: true })).toBeVisible();
    await expect(page.getByText('1,206 parties')).toBeVisible();
    await capture(page, 'parties');
});

test('a party search', async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('searchbox', { name: 'Search by name or identifier' }).fill('example');
    await page
        .getByRole('search', { name: 'Search by name or identifier' })
        .getByRole('button', { name: 'Search', exact: true })
        .click();
    await expect(page.getByText('Dr Pat Example')).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toHaveCount(0);
    await capture(page, 'parties-search');
});

test('the party list narrowed to one kind', async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('button', { name: 'Kind' }).click();
    await page.getByRole('option', { name: 'Group' }).click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toHaveCount(0);
    await expect(page.getByText('Ward 4')).toBeVisible();
    await expect(page.locator('#main').getByText('Acme Hospital')).toHaveCount(0);
});

test("a person's revealed identifier", async ({ page }) => {
    await page.goto('/parties');
    await page
        .getByRole('button', { name: /Reveal/ })
        .first()
        .click();
    await expect(page.getByText('SYN-BIG-2210')).toBeVisible();
    await capture(page, 'parties-reveal', { fullPage: false });
});

test('the registers of the access policy', async ({ page }) => {
    await page.goto('/access-policy/registers');
    await expect(page.getByRole('heading', { level: 1, name: 'Registers' })).toBeVisible();
    await expect(page.getByText('Professionals')).toBeVisible();
    await expect(page.getByText('4,210')).toBeVisible();
    await expect(page.getByText('Parties of kind Group').filter({ visible: true })).toBeVisible();
    await capture(page, 'registers');
});

test('the roles that hold a grant', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await expect(page.getByRole('heading', { level: 1, name: 'Roles and grants' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Ward 4 nurse' }).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Dr Alex Mock').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('Ended').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'grants');
});

test('the system agents', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('radio', { name: /System agents/ }).click();
    await expect(page.getByText('svc-lab-interface').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByText('City Lab').filter({ visible: true }).first()).toBeVisible();
    await capture(page, 'grants-agents');
});

test('a role with its grants and its performer', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('link', { name: 'Ward 4 nurse' }).filter({ visible: true }).first().click();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4 nurse' })).toBeVisible();
    await expect(page.getByText('scope=ward4').first()).toBeVisible();
    await expect(page.getByText('Ward 4 nursing team')).toBeVisible();
    await expect(page.getByText('Records office', { exact: false })).toBeVisible();
    await capture(page, 'role');
});

test("a party's relationships", async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('link', { name: 'Ward 4' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Ward 4' })).toBeVisible();
    await expect(page.getByText('7, of which 6 live')).toBeVisible();
    await expect(page.getByRole('cell', { name: /\d{4} to open/ }).first()).toBeVisible();
    await expect(page.getByRole('link', { name: 'Dr Pat Example' })).toBeVisible();
    await capture(page, 'party');
});

test("a party's details", async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('link', { name: 'Details' }).click();
    await expect(page.getByText('Building B, floor 4')).toBeVisible();
    await expect(page.getByText('v3')).toBeVisible();
    await capture(page, 'party-details');
});

test('a person', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003');
    await expect(page.getByRole('heading', { level: 1, name: 'Dr Pat Example' })).toBeVisible();
    await expect(page.getByText('SYN-BIG-2210')).toHaveCount(0);
    await expect(page.getByRole('link', { name: 'Ward 4' })).toBeVisible();
    await capture(page, 'person');
});

test('a role is given to a party with its days and reason', async ({ page }) => {
    await page.goto('/access-policy/grants');
    await page.getByRole('button', { name: 'Give a grant' }).click();
    const dialog = page.getByRole('dialog', { name: 'Give a grant' });
    await expect(dialog).toBeVisible();
    await dialog.getByRole('searchbox').fill('Lee');
    await dialog.getByRole('searchbox').press('Enter');
    await dialog.getByRole('button', { name: 'Lee Sample · Person' }).click();
    await dialog.getByRole('combobox', { name: 'Role' }).click();
    await page.getByRole('option', { name: 'Attending physician' }).click();
    await dialog.getByLabel('From').fill('2027-01-01');
    await dialog.getByLabel('Reason').fill('Joins Ward 4 from 1 January.');
    await capture(page, 'give-grant', { fullPage: false });
    await dialog.getByRole('button', { name: 'Give grant', exact: true }).click();
    await expect(page.getByText('The CDR gave the role.')).toBeVisible();
});

test('a name in several parts is locked on the edit form', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000003/edit');
    await expect(page.getByRole('heading', { level: 1, name: 'Edit Dr Pat Example' })).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Name', exact: true })).toBeDisabled();
    await expect(
        page.getByText('This party holds it in a form this page cannot change, so it stays as it is.'),
    ).toBeVisible();
    await capture(page, 'party-edit-locked');
});

test('a new party', async ({ page }) => {
    await page.goto('/parties');
    await page.getByRole('link', { name: 'New party' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'New party' })).toBeVisible();
    await page.getByLabel('Name', { exact: true }).fill('Ward 5');
    await page.getByLabel('Type').fill('Care unit');
    await page.getByLabel('Identifier namespace').fill('acme.unit');
    await page.getByLabel('Identifier', { exact: true }).fill('W5');
    await capture(page, 'party-new');
    await page.getByRole('button', { name: 'Create party' }).click();
    await expect(page).toHaveURL(/\/parties\/1f00aa00-0000-4000-8000-000000000002$/);
});

test('editing a party', async ({ page }) => {
    await page.goto('/parties/1f00aa00-0000-4000-8000-000000000002');
    await page.getByRole('link', { name: 'Edit' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Edit Ward 4' })).toBeVisible();
    await expect(page.getByLabel('Type')).toHaveValue('Care unit');
    await expect(page.getByLabel('Part of')).toHaveText(/Acme Hospital/);
    await capture(page, 'party-edit');
    await page.getByRole('button', { name: 'Save version 4' }).click();
    await expect(page).toHaveURL(/\/parties\/1f00aa00-0000-4000-8000-000000000002\/details$/);
});
