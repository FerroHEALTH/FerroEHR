// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

test('the archetype list', async ({ page }, info) => {
    await page.goto('/archetypes');
    await expect(page.getByRole('heading', { level: 1, name: 'Archetypes' })).toBeVisible();
    if (info.project.name !== 'phone')
        await expect(page.getByRole('columnheader')).toContainText(['Archetype id', 'ADL']);
    await capture(page, 'archetypes');
});

test('the archetype list narrowed to ADL 2', async ({ page }) => {
    await page.goto('/archetypes?adl=2');
    await expect(page.getByText('openEHR-EHR-CLUSTER.anatomical_location.v1.0.0')).toBeVisible();
    await expect(page.getByText('openEHR-EHR-OBSERVATION.pulse.v2')).toHaveCount(0);
});

test("an archetype's page", async ({ page }) => {
    await page.goto('/archetypes');
    await page.getByRole('link', { name: 'openEHR-EHR-OBSERVATION.blood_pressure.v2' }).click();
    await expect(
        page.getByRole('heading', { level: 1, name: 'openEHR-EHR-OBSERVATION.blood_pressure.v2' }),
    ).toBeVisible();
    await page.getByRole('treeitem', { name: 'at0004 Systolic DV_QUANTITY' }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'at0004 Systolic' })).toBeVisible();
    await expect(page.getByText('≥ 0, < 1000')).toBeVisible();
    await expect(page.getByText('Blood pressure · ADL 1.4 · published')).toBeVisible();
    await capture(page, 'archetype');
});

for (const width of [1280, 1508]) {
    test(`an archetype's page fits a window of ${width} px`, async ({ page }, info) => {
        test.skip(info.project.name !== 'desktop', 'the width is the test');
        await page.setViewportSize({ width, height: 900 });
        await page.goto('/archetypes/openEHR-EHR-OBSERVATION.blood_pressure.v2');
        await expect(page.getByRole('treeitem', { name: 'at0004 Systolic DV_QUANTITY' })).toBeVisible();
        await expect(page.getByRole('heading', { level: 2, name: 'Description' })).toBeVisible();
        await capture(page, `archetype-${width}`);
    });
}

/** Opens the upload from the list and chooses the invented ADL 2 archetype `id`. */
async function choose(page: Page, id: string) {
    await page.goto('/archetypes');
    await page.getByRole('link', { name: 'Upload an archetype' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Upload an archetype' })).toBeVisible();
    await page.getByLabel('Archetype file').setInputFiles({
        name: `${id}.adls`,
        mimeType: 'text/plain',
        buffer: Buffer.from(
            [
                'archetype (adl_version=2.4.0; rm_release=1.1.0)',
                `    ${id}`,
                'language',
                '    original_language = <[ISO_639-1::en]>',
                'description',
                '    lifecycle_state = <"in_development">',
                'definition',
                '    CLUSTER[id1] matches {*}',
                'terminology',
                '    term_definitions = <',
                '        ["en"] = <',
                '            ["id1"] = <',
                '                text = <"Bed">',
                '            >',
                '        >',
                '    >',
            ].join('\n'),
        ),
    });
    await expect(page.getByRole('radio', { name: 'ADL 2' })).toBeChecked();
}

test('uploading an archetype, which opens the list on it', async ({ page }) => {
    await choose(page, 'openEHR-EHR-CLUSTER.example_bed.v0.1.0');
    await expect(page.getByText('In development')).toBeVisible();
    await capture(page, 'archetype-upload');
    await page.getByRole('button', { name: 'Upload the archetype' }).click();
    await expect(page.getByText('The CDR stored the archetype.')).toBeVisible();
    await expect(page).toHaveURL(/\/archetypes\?q=openEHR-EHR-CLUSTER\.example_bed\.v0\.1\.0$/);
});

test('an archetype the CDR refuses says which rule it breaks', async ({ page }) => {
    await choose(page, 'openEHR-EHR-CLUSTER.example_invalid.v0.1.0');
    await page.getByRole('button', { name: 'Upload the archetype' }).click();
    await expect(page.getByText('The CDR refused this file as an archetype of this release.')).toBeVisible();
    await expect(page.getByText(/VATID: the node id id9 is not defined/)).toBeVisible();
    await capture(page, 'archetype-upload-refused');
});

test('an ADL 2 archetype the CDR already holds is named before the upload', async ({ page }) => {
    await choose(page, 'openEHR-EHR-CLUSTER.anatomical_location.v1.0.0');
    await expect(page.getByText('The CDR already holds an archetype with this id.')).toBeVisible();
});
