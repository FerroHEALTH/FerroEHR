// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test, type Page } from '@playwright/test';

import { capture } from '../capture';

test('the summary of a record', async ({ page }) => {
    await page.goto('/patients');
    await page.getByRole('link', { name: 'Jordan Sample' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Jordan Sample' })).toBeVisible();
    await expect(page.getByText('Community-acquired pneumonia')).toBeVisible();
    await expect(page.getByText('Amoxicillin 500 mg')).toBeVisible();
    await expect(page.getByText('3 open, 1 in the history, 5 ended')).toBeVisible();
    await expect(page.getByText(/^5 active/)).toBeVisible();
    await expect(page.getByText('NEWS2 score 5', { exact: false })).toBeVisible();
    await expect(page.getByText('38.6', { exact: true })).toBeVisible();
    // A doctor sees the allergies before anything else, without scrolling.
    await expect(page.getByText('Penicillin G (benzylpenicillin)')).toBeInViewport({ ratio: 1 });
    await expect(page.getByText('Latex', { exact: true })).toBeInViewport({ ratio: 1 });
    await expect(page.locator('[data-slot="card-title"]')).toHaveText([
        'Allergies and intolerances',
        'Vital signs',
        'Recent compositions',
        'Problems',
        'Medication',
    ]);
    await expect(page.getByText('Your view is logged')).toBeVisible();
    await expect(page.getByText('About foetus (Foetus 1), not the patient')).toBeVisible();
    await expect(page.getByText('Naproxen 250 mg')).toBeHidden();
    await expect(page.getByText('Ibuprofen 400 mg')).toBeVisible();
    await expect(
        page.getByRole('listitem').filter({ hasText: /Penicillin G|Latex|Rhesus D antigen|Ruled out/ }),
    ).toHaveText([/^Penicillin G/, /^Latex/, /^Rhesus D antigen/, /^Ruled out: Amoxicillin.*20 Aug 2026$/]);
    await expect(page.getByText('Amoxicillin', { exact: true })).toHaveCount(0);
    await expect(page.getByText('A person without a name').filter({ visible: true }).first()).toBeVisible();
    await expect(
        page
            .getByText(/^Committed /)
            .filter({ visible: true })
            .first(),
    ).toBeVisible();
    await capture(page, 'record-summary');
});

/** The invented records of `record.cdr.ts` by what they hold of allergies. */
const STATED = '/patients/5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b01';
const BESIDE = '/patients/5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b02';
const SILENT = '/patients/5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b03';

/** The card of `page` with the title `title`. */
const cardOf = (page: Page, title: string) =>
    page.locator('[data-slot="card"]').filter({ has: page.locator('[data-slot="card-title"]', { hasText: title }) });

test('what a record states about allergies, and that it states nothing', async ({ page }) => {
    const card = cardOf(page, 'Allergies and intolerances');
    const unavailable = cardOf(page, 'Stated as not available');
    const nothing = card.getByText('no statement that the patient has none', { exact: false });
    await page.goto(STATED);
    const said = card.getByRole('list', { name: 'Stated in the record' }).getByRole('listitem');
    await expect(said).toHaveCount(1);
    await expect(said).toContainText('not asked about insect venom');
    await expect(said).toContainText('1 Feb 2024');
    await expect(nothing).toHaveCount(0);
    await expect(page.getByText('No known medications')).toHaveCount(0);
    await expect(unavailable.getByRole('listitem')).toHaveCount(5);
    await expect(unavailable.getByRole('listitem').first()).toContainText('brought in unconscious');
    await unavailable.getByRole('button', { name: 'Show all 6' }).click();
    await expect(unavailable.getByRole('listitem')).toHaveCount(6);
    await capture(page, 'record-summary-stated');

    await page.goto(BESIDE);
    await expect(card.getByRole('listitem')).toHaveText([
        /^Penicillin G.*2 Nov 2026/,
        /^Latex.*12 Mar 2025/,
        /^Rhesus D antigen/,
        /No known allergy to medication.*1 Feb 2024/,
        /^Ruled out: Amoxicillin/,
    ]);
    await expect(unavailable).toHaveCount(0);
    await capture(page, 'record-summary-stated-beside');

    await page.goto(SILENT);
    await expect(nothing).toBeVisible();
    await expect(unavailable).toHaveCount(0);
    await capture(page, 'record-summary-stated-nothing');
});

test.describe('what a record states about allergies, in Dutch', () => {
    test.use({ locale: 'nl-NL' });

    test('each of the three records', async ({ page }) => {
        await page.goto(STATED);
        await expect(page.getByText('Vermeld als niet beschikbaar')).toBeVisible();
        await capture(page, 'record-summary-stated-nl');
        await page.goto(BESIDE);
        await expect(page.getByText('Vermeld in het dossier')).toBeVisible();
        await capture(page, 'record-summary-stated-beside-nl');
        await page.goto(SILENT);
        await expect(page.getByText('geen vermelding dat de patiënt er geen heeft', { exact: false })).toBeVisible();
        await capture(page, 'record-summary-stated-nothing-nl');
    });
});

test('the problems of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'All 9 problems of this record' }).click();
    await expect(page.getByRole('link', { name: 'Essential hypertension' })).toBeVisible();
    await expect(page.getByText('In “Current & Past Medical History”')).toBeVisible();
    await expect(page.getByText('Pulmonary tuberculosis')).toBeHidden();
    await expect(page.getByText('Appendicitis')).toBeHidden();
    await capture(page, 'record-problems');
    await page.getByRole('tab', { name: /In the history/ }).click();
    await expect(page.getByRole('link', { name: 'Pulmonary tuberculosis' })).toBeVisible();
    await expect(
        page.getByText('Past or inactive by its status, or in the history without an end date.'),
    ).toBeVisible();
    await capture(page, 'record-problems-history');
    await page.getByRole('tab', { name: /Ended/ }).click();
    await expect(page.getByRole('link', { name: 'Appendicitis' })).toBeVisible();
    await expect(page.getByRole('tab', { name: /Ended/ })).toHaveAttribute('aria-selected', 'true');
    await capture(page, 'record-problems-resolved');
});

test('the medication of a record', async ({ page }) => {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Medication', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Enoxaparin 40 mg' })).toBeVisible();
    await expect(page.getByText('Stopped', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(page.getByText('Cancelled', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(
        page.getByText('1 step in this record ended or halted an order and does not say which.'),
    ).toBeVisible();
    await capture(page, 'record-medication');
});

/** Opens the laboratory results of the record, which start at the C-reactive protein. */
async function openResults(page: Page) {
    await page.goto('/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821');
    await page.getByRole('link', { name: 'Results', exact: true }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'C-reactive protein' })).toBeVisible();
}

test('the laboratory results of a record', async ({ page }) => {
    await openResults(page);
    await expect(page.getByText('reference range 0 to 10', { exact: false })).toBeVisible();
    // The latest results open on their own week, and the one of three weeks earlier is a period away.
    const drawn = page.locator('[data-slot="chart"] svg text');
    await expect(
        page.getByText('1 older value is not in this period; the table has it.', { exact: false }),
    ).toBeVisible();
    await expect(drawn.filter({ hasText: '27 Nov' })).toHaveCount(0);
    await expect(page.getByRole('cell', { name: '< 5 mg/L', exact: true })).toBeVisible();
    await capture(page, 'record-results');
    await page.getByRole('button', { name: 'All', exact: true }).click();
    // Several results of one day and one three weeks earlier: a day stands on the axis once.
    await expect(drawn.filter({ hasText: '27 Nov' })).toHaveCount(1);
    await expect(drawn.filter({ hasText: '18 Dec' })).toHaveCount(1);
    // The one result with a bound, "< 5", has its own mark in the plot; the legend repeats that mark as its key.
    await expect(page.locator('[data-slot="chart-bound"][data-bound="under"] .recharts-line-dot')).toHaveCount(1);
    await expect(page.getByText('At most the value shown')).toBeVisible();
    await capture(page, 'record-results-all');
});

test('a laboratory result pointed at in the chart', async ({ page }) => {
    await openResults(page);
    await page.getByRole('button', { name: 'All', exact: true }).click();
    await page.getByRole('button', { name: /Potassium/ }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'Potassium' })).toBeVisible();
    await expect(page.getByRole('cell', { name: '4.0 mmol/L', exact: true }).first()).toBeVisible();
    await expect(page.getByRole('cell', { name: '4 mmol/L', exact: true }).first()).toBeVisible();
    // Pointed at, the newest point reads as the table writes it.
    const chart = page.locator('[data-slot="chart"]');
    await chart.scrollIntoViewIfNeeded();
    const newest = await chart.locator('.recharts-line-dot').last().boundingBox();
    if (newest === null) throw new Error('the chart draws no point');
    await page.mouse.move(newest.x + newest.width / 2, newest.y + newest.height / 2);
    await expect(chart.getByText('4.1 mmol/L', { exact: true })).toBeVisible();
    // A full page is captured in another size, which takes the pointed value away.
    await capture(page, 'record-results-pointed', { fullPage: false });
    await capture(page, 'record-results-potassium');
});

test('a picked laboratory result comes into view, and the list is one press away', async ({ page }, info) => {
    await openResults(page);
    const back = page.getByRole('button', { name: 'Back to the list' });
    const ferritin = page.getByRole('button', { name: /Ferritin/ });
    const heading = page.getByRole('heading', { level: 2, name: 'Ferritin' });
    if (info.project.name !== 'phone') {
        // Both are in sight: the page stands still.
        const potassium = page.getByRole('button', { name: /Potassium/ });
        await potassium.click();
        await expect(page.getByRole('heading', { level: 2, name: 'Potassium' })).toBeInViewport({ ratio: 1 });
        await expect(potassium).toBeFocused();
        expect(await page.evaluate(() => window.scrollY), 'the page stands still').toBe(0);
        // The heading is scrolled out of sight: it comes back, and the row stays in sight.
        await ferritin.scrollIntoViewIfNeeded();
        await ferritin.click();
        await expect(heading).toBeInViewport({ ratio: 1 });
        await expect(back).toBeHidden();
        await expect(ferritin).toBeFocused();
        await expect(ferritin).toBeInViewport({ ratio: 1 });
        return;
    }
    await ferritin.scrollIntoViewIfNeeded();
    await ferritin.click();
    await expect(heading).toBeInViewport({ ratio: 1 });
    await expect(heading).toBeFocused();
    await capture(page, 'record-results-picked', { fullPage: false });
    await back.click();
    await expect(ferritin).toBeFocused();
    await expect(ferritin).toBeInViewport({ ratio: 1 });
});

test('laboratory results that are words or very small', async ({ page }) => {
    await openResults(page);
    await page.getByRole('button', { name: 'All', exact: true }).click();
    await page.getByRole('button', { name: /Troponin T/ }).click();
    await expect(page.getByRole('cell', { name: '< 5 ng/L', exact: true })).toBeVisible();
    await page.getByRole('button', { name: /Influenza A RNA/ }).click();
    await expect(page.getByRole('cell', { name: 'Not detected', exact: true })).toBeVisible();
    await capture(page, 'record-results-text');
    await page.getByRole('button', { name: /Blood group/ }).click();
    await expect(page.getByRole('cell', { name: 'Example', exact: true })).toBeVisible();
    await page.getByRole('button', { name: /Thyrotropin/ }).click();
    await expect(page.getByRole('cell', { name: '0.0004 mIU/L', exact: true })).toBeVisible();
    await capture(page, 'record-results-small');
});

test('a laboratory result with a long name, and times that are not complete', async ({ page }) => {
    await openResults(page);
    await page.getByRole('button', { name: 'All', exact: true }).click();
    await page.getByRole('button', { name: /Extended-spectrum beta-lactamase/ }).click();
    await expect(page.getByRole('heading', { level: 2, name: /Extended-spectrum beta-lactamase/ })).toBeVisible();
    await capture(page, 'record-results-long');
    await page.getByRole('button', { name: /Ferritin/ }).click();
    for (const time of [
        '18 Dec 2026, 10 h',
        '17 Dec 2026, 10:42',
        '16 Dec 2026, 10:42 UTC+02:00',
        '10 Dec 2026, 09:15',
        '9 Dec 2026, 08:15 UTC',
        'May 2026',
        'before the summer (not a readable date)',
    ])
        await expect(page.getByRole('cell', { name: time, exact: true })).toBeVisible();
    await expect(page.getByTitle('2026-12-10T08:15:00Z')).toHaveText('10 Dec 2026, 09:15');
    // The newest result has no minutes, so the line under the chart names the last one drawn.
    await expect(page.getByText('to 17 Dec 2026, the last of them 46 ug/L.', { exact: false })).toBeVisible();
    await expect(
        page.getByText('3 results are in the table only: their time is not complete.', { exact: false }),
    ).toBeVisible();
    await capture(page, 'record-results-times');
});

test('a record the CDR refuses is its refusal, never an empty record', async ({ page }) => {
    await page.goto('/patients/a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177');
    await expect(page.getByRole('heading', { level: 1, name: 'You may not read this record' })).toBeVisible();
    await expect(page.getByText('You have no care relationship with this patient.')).toBeVisible();
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await expect(page.getByText('Robin Example')).toHaveCount(0);
    await capture(page, 'record-refused');
});

test('a record that is not queryable shows what it holds', async ({ page }) => {
    await page.goto('/patients/f61a7d09-8e2b-4a3c-9d4f-1b6c0e8a5520');
    await expect(page.getByText('Not queryable').filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'Allergies and intolerances' })).toBeVisible();
    await expect(page.getByText('The CDR returned no')).toHaveCount(0);
    await capture(page, 'record-not-queryable');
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

test('a problem that came back, and the drafts of a record', async ({ page }) => {
    const record = '/patients/c82b5e16-4d7a-4f90-b3e1-6a0d9c2f5520';
    await page.goto(record);
    await expect(page.getByText('2 drafts replace a finished version in the lists.')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Finished version 3' })).toHaveAttribute('href', /::3$/);
    await expect(page.getByRole('link', { name: 'Finished version 1' })).toBeVisible();
    await expect(
        page.getByRole('listitem').filter({ hasText: /^Invasive ductal carcinoma.*Draft.*Relapsed/ }),
    ).toBeVisible();
    await expect(page.getByRole('listitem').filter({ hasText: /^Diffuse large B-cell.*In remission/ })).toBeVisible();
    await expect(page.getByRole('listitem').filter({ hasText: /^Amoxicillin with.*Draft/ })).toBeVisible();
    await expect(page.getByRole('listitem').filter({ hasText: /^Latex.*Draft/ })).toHaveCount(0);
    await capture(page, 'record-summary-drafts');
    await page.goto(`${record}/problems`);
    await expect(page.getByRole('tab', { name: 'Open 3' })).toBeVisible();
    await expect(page.getByText('Relapsed', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(page.getByText('In remission', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(page.getByText('Draft', { exact: true }).filter({ visible: true })).toHaveCount(1);
    await expect(page.getByText('End or remission: 16 Aug 2021').filter({ visible: true })).toBeVisible();
    await capture(page, 'record-problems-relapsed');
    await page.goto(`${record}/medication`);
    await expect(page.getByText('State not known').filter({ visible: true })).toBeVisible();
    await expect(page.getByText('Draft', { exact: true }).filter({ visible: true })).toHaveCount(2);
    await capture(page, 'record-medication-drafts');
    await page.goto(`${record}/results`);
    await expect(page.getByRole('heading', { level: 2, name: /Neutrophil granulocytes/ })).toBeVisible();
    await expect(page.getByRole('cell', { name: /1\.2 10\*9\/L\s*Draft/ })).toBeVisible();
    await capture(page, 'record-results-drafts');
});
