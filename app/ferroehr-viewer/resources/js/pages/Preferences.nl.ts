// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Preferences.en';

/** The words of `pages/Preferences.tsx` in Dutch. */
export const preferences: typeof en.preferences = {
    title: 'Voorkeuren',
    siteZone: 'De tijdzone van de locatie, {zone}',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    preferences: 'Voorkeuren',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    preferencesSaved: 'Uw voorkeuren zijn in deze browser bewaard.',
};
