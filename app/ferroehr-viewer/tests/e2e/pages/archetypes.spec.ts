// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('the archetype list', async ({ page }, info) => {
    await page.goto('/archetypes');
    await expect(page.getByRole('heading', { level: 1, name: 'Archetypes' })).toBeVisible();
    await expect(page.getByText('In development')).toBeVisible();
    if (info.project.name !== 'phone')
        await expect(page.getByRole('columnheader')).toContainText([
            'Archetype id',
            'Concept',
            'ADL',
            'Templates',
            'Lifecycle',
            'Uploaded',
        ]);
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
    await page.getByRole('treeitem', { name: /Systolic/ }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'at0004 Systolic' })).toBeVisible();
    await expect(page.getByText('≥ 0, < 1000')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Example vital signs.v1' })).toBeVisible();
    await capture(page, 'archetype');
});

test('uploading an archetype', async ({ page }) => {
    await page.goto('/archetypes');
    await page.getByRole('link', { name: 'Upload an archetype' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Upload an archetype' })).toBeVisible();
    await page.getByLabel('Archetype file').setInputFiles({
        name: 'openEHR-EHR-CLUSTER.example_bed.v0.1.0.adls',
        mimeType: 'text/plain',
        buffer: Buffer.from(
            [
                'archetype (adl_version=2.4.0; rm_release=1.1.0)',
                '    openEHR-EHR-CLUSTER.example_bed.v0.1.0',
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
    await expect(page.getByText('In development')).toBeVisible();
    await capture(page, 'archetype-upload');
    await page.getByRole('button', { name: 'Upload the archetype' }).click();
    await expect(page.getByText('The CDR stored the archetype.')).toBeVisible();
});
