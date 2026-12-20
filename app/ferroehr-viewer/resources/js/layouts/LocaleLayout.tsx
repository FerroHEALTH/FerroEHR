// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { I18nProvider, ThemeProvider, useRecentRequests } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';
import { useEffect, type ReactNode } from 'react';

/**
 * Gives every page the language, time zone, date format and density the user chose, the site's
 * time zone when they chose none, and keeps the page's request id for Help.
 */
export function LocaleLayout({ children }: Readonly<{ children: ReactNode }>) {
    const { locale, preferences, site, requestId } = usePage().props;
    useEffect(() => {
        document.documentElement.lang = locale ?? 'en';
    }, [locale]);
    useRecentRequests(requestId ?? null);
    return (
        <ThemeProvider density={preferences?.density}>
            <I18nProvider
                locale={writingTag(locale ?? 'en')}
                timeZone={preferences?.timeZone ?? site?.time_zone ?? 'UTC'}
                dateFormat={preferences?.dateFormat ?? 'medium'}
            >
                {children}
            </I18nProvider>
        </ThemeProvider>
    );
}

/**
 * The BCP 47 tag the page's numbers and dates follow for a language: English pages write the day
 * before the month ("16 Dec 2026", `en-GB`), as the design of record does, and every other language
 * its own order. No specification governs this: our own design.
 */
export function writingTag(language: string): string {
    return language === 'en' ? 'en-GB' : language;
}
