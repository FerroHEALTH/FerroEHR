// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

test('several changes are committed as one contribution', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions');
    await page.getByRole('link', { name: 'Commit several changes' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'New composition' }).click();
    await page.getByRole('combobox', { name: 'Template' }).click();
    await page.getByRole('option').first().click();
    await page.getByRole('combobox', { name: 'Setting' }).click();
    await page.getByRole('option', { name: 'Secondary medical care' }).click();
    await page.getByRole('button', { name: 'Body temperature', exact: true }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.5');
    await capture(page, 'record-contribution-stage');
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'EHR status' }).click();
    await expect(page.getByText('A change is open and not staged.', { exact: false })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Commit 1 change' })).toBeDisabled();
    await page.getByRole('switch', { name: 'Queryable' }).click();
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page.getByRole('button', { name: 'Stage a change' }).click();
    await page.getByRole('menuitem', { name: 'New version of a composition' }).click();
    await page.getByRole('combobox', { name: 'Composition' }).click();
    await page
        .getByRole('option', { name: /^Vital signs/ })
        .first()
        .click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('999');
    await page.getByRole('button', { name: 'Stage this change' }).click();
    await page
        .getByRole('textbox', { name: 'Description' })
        .fill('Night shift handover: note, corrected reading, status checked.');
    await capture(page, 'record-contribution-new');
    await page.getByRole('button', { name: 'Commit 3 changes' }).click();
    await expect(page.getByText(/A newer version of one of these was saved/)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Commit 3 changes' })).toBeVisible();
    await capture(page, 'record-contribution-stale');
    await page.getByRole('button', { name: /^Edit Vital signs/ }).click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('37.9');
    await page.getByRole('button', { name: 'Update this change' }).click();
    await page.getByRole('button', { name: 'Commit 3 changes' }).click();
    await expect(page.getByText('The CDR committed every change as one contribution.')).toBeVisible();
});

/** The words of the page in each language the refusal is captured in. */
const WORDS = {
    en: {
        stage: 'Stage a change',
        status: 'EHR status',
        queryable: 'Queryable',
        add: 'Stage this change',
        version: 'New version of a composition',
        composition: 'Composition',
        description: 'Description',
        commit: 'Commit 2 changes',
        refused: 'The CDR refused one of the changes, so it committed none of them.',
        places: 'The CDR refuses this change. What is not allowed stands at:',
    },
    nl: {
        stage: 'Wijziging klaarzetten',
        status: 'EHR-status',
        queryable: 'Doorzoekbaar',
        add: 'Wijziging klaarzetten',
        version: 'Nieuwe versie van een compositie',
        composition: 'Compositie',
        description: 'Omschrijving',
        commit: '2 wijzigingen vastleggen',
        refused: 'Het CDR heeft een van de wijzigingen geweigerd en dus geen enkele vastgelegd.',
        places: 'Het CDR weigert deze wijziging. Wat niet mag staat bij:',
    },
};

/** Commits a change of the status and one the CDR refuses, and holds the page to what it says of the refusal. */
async function refusal(page: Page, words: (typeof WORDS)['en'], name: string) {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/contributions/new');
    await page.getByRole('button', { name: words.stage }).first().click();
    await page.getByRole('menuitem', { name: words.status }).click();
    await page.getByRole('switch', { name: words.queryable }).click();
    await page.getByRole('button', { name: words.add }).last().click();
    await page.getByRole('button', { name: words.stage }).first().click();
    await page.getByRole('menuitem', { name: words.version }).click();
    await page.getByRole('combobox', { name: words.composition }).click();
    await page
        .getByRole('option', { name: /^Vital signs/ })
        .first()
        .click();
    await page.getByRole('textbox', { name: /^Temperature/ }).fill('998');
    await page.getByRole('button', { name: words.add }).last().click();
    await page.getByRole('textbox', { name: words.description }).fill('Corrected reading.');
    await page.getByRole('button', { name: words.commit }).click();
    await expect(page.getByText(words.refused)).toBeVisible();
    await expect(page.getByRole('button', { name: words.commit })).toBeVisible();
    await expect(page.getByRole('textbox', { name: /^Temperature/ })).toHaveValue('998');
    // The page leads to the refused temperature, beside the unit the template does not allow.
    await expect(
        page.getByText(
            `${words.places} Body temperature › Any event › Temperature; Height › Any event › Height/Length.`,
        ),
    ).toBeVisible();
    await capture(page, name);
}

test('a refused contribution names the change it was refused for and keeps the others', async ({ page }) => {
    await refusal(page, WORDS.en, 'record-contribution-refused');
});

test.describe('in Dutch', () => {
    test.use({ locale: 'nl-NL' });

    test('a refused contribution names the change it was refused for', async ({ page }) => {
        await refusal(page, WORDS.nl, 'record-contribution-refused-nl');
    });
});
