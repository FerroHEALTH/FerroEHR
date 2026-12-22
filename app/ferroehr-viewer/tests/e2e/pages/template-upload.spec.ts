// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

test('uploading a template', async ({ page }) => {
    await page.goto('/templates');
    await page.getByRole('link', { name: 'Upload a template' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Upload a template' })).toBeVisible();
    await page.getByLabel('Template file').setInputFiles({
        name: 'example-wound-care.v1.opt',
        mimeType: 'application/xml',
        buffer: Buffer.from(
            '<template xmlns="http://schemas.openehr.org/v1"><template_id><value>Example wound care.v1</value></template_id>' +
                '<definition><archetype_id><value>openEHR-EHR-COMPOSITION.encounter.v1</value></archetype_id>' +
                '<archetype_id><value>openEHR-EHR-OBSERVATION.wound_assessment.v1</value></archetype_id>' +
                '<archetype_id><value>openEHR-EHR-CLUSTER.anatomical_location.v1</value></archetype_id></definition></template>',
        ),
    });
    await expect(page.getByText('Example wound care.v1')).toBeVisible();
    await expect(page.getByRole('cell', { name: 'openEHR-EHR-OBSERVATION.wound_assessment.v1' })).toBeVisible();
    await capture(page, 'template-upload');
    await page.getByRole('button', { name: 'Upload the template' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Example vital signs.v1' })).toBeVisible();
});
