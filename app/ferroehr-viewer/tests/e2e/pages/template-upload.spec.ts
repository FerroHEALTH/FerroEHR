// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

/** An invented OPT of the id `id`. */
const opt = (id: string) =>
    Buffer.from(
        `<template xmlns="http://schemas.openehr.org/v1"><template_id><value>${id}</value></template_id>` +
            '<definition><archetype_id><value>openEHR-EHR-COMPOSITION.encounter.v1</value></archetype_id>' +
            '<archetype_id><value>openEHR-EHR-OBSERVATION.blood_pressure.v2</value></archetype_id>' +
            '<archetype_id><value>openEHR-EHR-CLUSTER.anatomical_location.v1</value></archetype_id></definition></template>',
    );

/** Opens the upload from the list and chooses the file `name` of `buffer`. */
async function choose(page: Page, name: string, buffer: Buffer) {
    await page.goto('/templates');
    await page.getByRole('link', { name: 'Upload a template' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Upload a template' })).toBeVisible();
    await page.getByLabel('Template file').setInputFiles({ name, mimeType: 'application/xml', buffer });
}

const upload = (page: Page) => page.getByRole('button', { name: 'Upload the template' });

test('uploading an ADL 1.4 template, which the list then shows', async ({ page }) => {
    await choose(page, 'example-vital-signs.v1.opt', opt('Example vital signs.v1'));
    await expect(page.getByText('Example vital signs.v1', { exact: true })).toBeVisible();
    await expect(page.getByRole('cell', { name: 'openEHR-EHR-OBSERVATION.blood_pressure.v2' })).toBeVisible();
    await capture(page, 'template-upload');
    await upload(page).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Example vital signs.v1' })).toBeVisible();
    await expect(page.getByText('The CDR stored the template.')).toBeVisible();
    await page.goto('/templates');
    await expect(page.getByRole('link', { name: 'Example vital signs.v1' })).toBeVisible();
});

test('uploading an ADL 2 template', async ({ page }) => {
    await choose(
        page,
        'problem-list.adlt',
        Buffer.from(
            'operational_template (adl_version=2.4.0; rm_release=1.1.0; generated)\n' +
                '    openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0\n',
        ),
    );
    await expect(page.getByRole('radio', { name: 'ADL 2' })).toBeChecked();
    await expect(page.getByText('openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0')).toBeVisible();
    await upload(page).click();
    await expect(page.getByText('The CDR stored the template.')).toBeVisible();
});

test('a file that is no template says why the CDR refused it', async ({ page }) => {
    await choose(page, 'letter.opt', Buffer.from('Dear colleague,'));
    await expect(page.getByText('No template id found')).toBeVisible();
    await upload(page).click();
    await expect(page.getByText('The CDR refused this file as a template of this release.')).toBeVisible();
    await expect(page.getByRole('alert').getByText(/the document has no root element/)).toBeVisible();
    await capture(page, 'template-upload-refused');
    await page.getByLabel('Template file').setInputFiles({
        name: 'example-vital-signs.v1.opt',
        mimeType: 'application/xml',
        buffer: opt('Example vital signs.v1'),
    });
    await expect(page.getByText('The CDR refused this file as a template of this release.')).toHaveCount(0);
});

test('a template the CDR already holds is refused by its id', async ({ page }) => {
    await choose(page, 'held.opt', opt('Example held.v1'));
    await upload(page).click();
    await expect(page.getByText('The CDR already holds a template with this id.')).toBeVisible();
});

test('a file that is too large is refused before it is sent', async ({ page }) => {
    await choose(page, 'large.opt', Buffer.alloc(16 * 1024 * 1024 + 1, ' '));
    await expect(page.getByText('This file is too large. The viewer takes a file of at most 16 MB.')).toBeVisible();
    await expect(upload(page)).toBeDisabled();
});

test('an account without the right to upload reads what it lacks', async ({ page }) => {
    await choose(page, 'forbidden.opt', opt('Example forbidden.v1'));
    await upload(page).click();
    await expect(page.getByText('The CDR refused your account for this change.')).toBeVisible();
    await expect(page.getByText(/^Your role may not store templates or archetypes\./)).toBeVisible();
    await capture(page, 'template-upload-forbidden');
});
