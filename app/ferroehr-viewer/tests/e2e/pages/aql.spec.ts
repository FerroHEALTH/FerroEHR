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
    await page.getByRole('radio', { name: 'Table' }).click();
    for (const [name, file] of [
        ['Export CSV', /^query-result-\d{4}-\d{2}-\d{2}\.csv$/],
        ['Export JSON', /^query-result-\d{4}-\d{2}-\d{2}\.json$/],
    ] as const) {
        const saved = page.waitForEvent('download');
        await page.getByRole('button', { name }).click();
        expect((await saved).suggestedFilename()).toMatch(file);
    }
    await page.route('**/queries/export', (route) =>
        route.fulfill({ status: 400, contentType: 'application/json', body: '{"kind":"refused","status":400}' }),
    );
    await page.getByRole('button', { name: 'Export CSV' }).click();
    await expect(page.getByRole('alert').filter({ hasText: 'An export holds every row or none.' })).toBeVisible();
    await capture(page, 'query-export-refused');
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

test('a value alone in its series has a mark in the chart', async ({ page }) => {
    await page.goto('/queries/aql');
    await page
        .getByRole('textbox', { name: 'AQL', exact: true })
        .fill(
            [
                'SELECT c/context/start_time/value AS time, p/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude AS pulse,',
                '  w/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude AS weight',
                'FROM EHR e CONTAINS COMPOSITION c',
                '  CONTAINS (OBSERVATION p[openEHR-EHR-OBSERVATION.pulse.v2] OR OBSERVATION w[openEHR-EHR-OBSERVATION.body_weight.v2])',
            ].join('\n'),
        );
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await page.getByRole('radio', { name: 'Chart' }).click();
    await expect(page.locator('.recharts-line-dot')).toHaveCount(4);
    await capture(page, 'query-chart-lone-value');
});

test('the pages of a result stay pages of the query that ran', async ({ page }) => {
    await page.goto('/queries/aql');
    const editor = page.getByRole('textbox', { name: 'AQL', exact: true });
    const first = 'SELECT c/name/value AS name, c/name/value AS name FROM EHR e CONTAINS COMPOSITION c';
    await editor.fill(first);
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'first query 1', exact: true })).toBeVisible();
    // An absent value is not the text "-", and each column of one name keeps its own values.
    await expect(page.getByRole('cell', { name: 'no value', exact: true })).toHaveCount(1);
    await expect(page.getByRole('cell', { name: '-', exact: true })).toHaveCount(1);
    await expect(page.getByRole('cell', { name: 'other 3', exact: true })).toBeVisible();
    await expect(page.getByText('The query has no ORDER BY', { exact: false })).toBeVisible();
    await editor.fill(`${first} WHERE c/name/value = $name`);
    await expect(page.getByText('These rows are of the query as you last ran it.', { exact: false })).toBeVisible();
    await capture(page, 'query-aql-changed');
    await page.getByRole('button', { name: 'Next page' }).click();
    await expect(page.getByRole('cell', { name: 'first query 26', exact: true })).toBeVisible();
    await expect(page.getByText('second query', { exact: false })).toHaveCount(0);
});
