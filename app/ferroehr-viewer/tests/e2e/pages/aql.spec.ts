// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';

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
    await page.getByRole('radio', { name: 'Chart' }).click();
    await expect(page.getByText('4 rows over time.', { exact: false })).toBeVisible();
    await expect(page.locator('.recharts-line-dot')).toHaveCount(4);
    await capture(page, 'query-aql-chart');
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
