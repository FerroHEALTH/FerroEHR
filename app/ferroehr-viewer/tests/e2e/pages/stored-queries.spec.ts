// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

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
    await choose(page.getByRole('menuitem', { name: 'Delete this version…' }));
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

test('the stored queries that take one parameter, and one opened in Query', async ({ page }) => {
    await page.goto('/queries/stored');
    await page.getByRole('button', { name: 'Parameters', exact: true }).click();
    await choose(page.getByRole('option', { name: /\$since/ }));
    await page.keyboard.press('Escape');
    await expect(page.getByRole('link', { name: 'latest_blood_pressure', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Row actions' }).first().click();
    await capture(page, 'stored-queries-menu', { fullPage: false });
    await choose(page.getByRole('menuitem', { name: 'Open in Query' }));
    await expect(page).toHaveURL(/\/queries\/aql\?from=/);
    await expect(page.getByText(/^Valid AQL 1\.1\./)).toBeVisible();
});

test('a version the CDR does not hold shows no AQL and does not run', async ({ page }) => {
    await page.goto('/queries/stored/org.example.vitals::latest_blood_pressure/run');
    await expect(page.getByText('AQL, version 1.1.0')).toBeVisible();
    await page.getByRole('radio', { name: /Exact version/ }).click();
    await expect(page.getByText('Type a version to see its AQL.').first()).toBeVisible();
    await page.getByRole('textbox', { name: 'Version' }).fill('1.2.0');
    await expect(page.getByText('The CDR holds no version of this query that matches.').first()).toBeVisible();
    await expect(page.getByText('AQL, version 1.1.0')).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Run', exact: true })).toBeDisabled();
    await capture(page, 'stored-query-no-version');
    await page.getByRole('textbox', { name: 'Version' }).fill('1.0.0');
    await expect(page.getByText('AQL, version 1.0.0')).toBeVisible();
});
