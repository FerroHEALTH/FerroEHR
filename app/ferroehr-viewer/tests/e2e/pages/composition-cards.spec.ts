// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';
import { choose } from '../pick';

const RECORD = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';

/** The form of the International Patient Summary, whose sections hold several entries each. */
const SUMMARY = `${RECORD}/compositions/new?template=Example%20patient%20summary.v1`;

/** The button that folds the entry `name`, the first of that name. */
const entry = (page: Page, name: string) => page.getByRole('button', { name, exact: true }).first();

/** Holds the page to its screen: nothing scrolls sideways at any of the widths a person has. */
async function fits(page: Page, project: string) {
    const own = page.viewportSize() ?? { width: 1440, height: 900 };
    for (const width of project === 'phone' ? [390] : [1280, 1508]) {
        await page.setViewportSize({ width, height: own.height });
        const wide = await page.evaluate(() => document.documentElement.scrollWidth);
        expect(wide, `the page at ${width} px`).toBeLessThanOrEqual(width);
    }
    if (project !== 'phone') await page.setViewportSize(own);
}

test('each entry of a section has a card of its own, folded until it is needed', async ({ page }, info) => {
    await page.goto(SUMMARY);
    await expect(page.getByRole('heading', { level: 3, name: 'Problem List', exact: true })).toBeVisible();
    for (const name of ['Problem/Diagnosis', 'Exclusion - global', 'Absence of information']) {
        await expect(page.getByRole('heading', { level: 4, name, exact: true }).first()).toBeVisible();
        await expect(entry(page, name)).toHaveAttribute('aria-expanded', 'false');
    }
    await entry(page, 'Problem/Diagnosis').focus();
    await page.keyboard.press('Enter');
    await expect(entry(page, 'Problem/Diagnosis')).toHaveAttribute('aria-expanded', 'true');
    const name = page.getByRole('textbox', { name: /^Problem\/Diagnosis name/ }).first();
    await name.fill('Asthma');
    await fits(page, info.project.name);
    await capture(page, 'composition-new-sections');
    // A folded entry says that it holds a value, and keeps it.
    await entry(page, 'Problem/Diagnosis').focus();
    await page.keyboard.press('Space');
    await expect(name).toBeHidden();
    await expect(page.getByText('Filled in', { exact: true })).toBeVisible();
    await page.keyboard.press('Space');
    await expect(name).toHaveValue('Asthma');
});

test('a refused save lists each value and leads to it, in a folded entry too', async ({ page }, info) => {
    await page.goto(SUMMARY);
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await choose(page.getByRole('option', { name: 'Home', exact: true }));
    await entry(page, 'Body weight').click();
    await page.getByRole('textbox', { name: /^Weight/ }).fill('heavy');
    await entry(page, 'Body temperature').click();
    const temperature = page.getByRole('textbox', { name: /^Temperature/ });
    await temperature.fill('warm');
    await entry(page, 'Body temperature').click();
    await expect(temperature).toBeHidden();
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('2 values were refused. Nothing is saved.')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Vital Signs › Body weight › Weight' })).toBeVisible();
    await expect(temperature).toHaveValue('warm');
    await fits(page, info.project.name);
    await capture(page, 'composition-new-sections-refused');
    await entry(page, 'Body temperature').click();
    await expect(temperature).toBeHidden();
    await page.getByRole('link', { name: 'Vital Signs › Body temperature › Temperature' }).click();
    await expect(temperature).toBeFocused();
});

test('a weight without a unit is refused at its unit', async ({ page }, info) => {
    await page.goto(SUMMARY);
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await choose(page.getByRole('option', { name: 'Home', exact: true }));
    await entry(page, 'Body weight').click();
    await page.getByRole('textbox', { name: /^Weight/ }).fill('71.5');
    const unit = page.getByRole('combobox', { name: 'Unit of Weight' });
    await expect(unit).toContainText('Unit');
    await page.getByRole('button', { name: 'Commit composition' }).click();
    await expect(page.getByText('Pick the unit of this value.').first()).toBeVisible();
    const listed = page.getByRole('listitem').filter({ hasText: 'Vital Signs › Body weight › Weight' });
    await expect(listed).toContainText('Pick the unit of this value.');
    await expect(unit).toHaveAttribute('aria-invalid', 'true');
    await fits(page, info.project.name);
    await capture(page, 'composition-new-unit-asked');
});
