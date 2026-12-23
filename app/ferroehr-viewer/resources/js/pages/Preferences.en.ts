// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Preferences.tsx` in English. */
export const preferences = {
    title: 'Preferences',
    siteZone: "The site's time zone, {zone}",
    purpose: 'Purpose of use',
    purposeLine: 'The CDR records it with everything you read and write.',
    noPurpose: 'As the site declares it',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    preferences: 'Preferences',
};

/** What the shell says once after a write of this page. */
export const notices = {
    preferencesSaved: 'Your preferences are saved in this browser.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        preferences: typeof preferences;
    }
    interface PageNav {
        preferences: string;
    }
}
