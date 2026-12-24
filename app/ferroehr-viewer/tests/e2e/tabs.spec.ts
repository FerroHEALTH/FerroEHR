// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

// Every page answers `Referrer-Policy: no-referrer`, so the server learns which page a form belongs
// to from the `Console-Page` header, and never from the last page the session saw in any tab.
test('a refused form goes back to its own page with a second tab open', async ({ page, context }) => {
    await page.goto('/preferences');
    const save = page.getByRole('button', { name: 'Save' });
    await expect(save).toBeVisible();
    const second = await context.newPage();
    await second.goto('/parties');
    await expect(second.getByRole('heading', { level: 1, name: 'Parties' })).toBeVisible();

    // The form offers only what the server takes, so the density it sends is changed on the way.
    await page.route('**/preferences', async (route) => {
        if (route.request().method() !== 'PUT') {
            return route.continue();
        }
        const form = route.request().postDataJSON() as Record<string, unknown>;
        return route.continue({ postData: JSON.stringify({ ...form, density: 'invented' }) });
    });
    const answered = page.waitForResponse(
        (response) => response.request().method() === 'GET' && response.request().redirectedFrom() !== null,
    );
    await save.click();
    const drawn = (await (await answered).json()) as { url: string; props: { errors: Record<string, unknown> } };
    expect(drawn.url).toBe('/preferences');
    expect(Object.keys(drawn.props.errors)).toEqual(['density']);
    await expect(page).toHaveURL(/\/preferences$/);
    await expect(second).toHaveURL(/\/parties$/);
});
