// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    PreferencesPage,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    useTheme,
    type PreferenceValues,
} from '@ferrohealth/ui';
import { Head, Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { languages, useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { everyShortcut } from '@/lib/shortcuts';
import type { FrameProps } from '@/types/global';
import type { Part, Purpose } from '@/types/view';

/** The user's choices, kept in this browser; the theme stays with the browser's own storage. */
export default function Preferences({ purposes }: Readonly<{ purposes: Part<Purpose[]> }>) {
    const t = useViewerMessages();
    const { locale, site, preferences } = usePage().props;
    const { theme, setTheme } = useTheme();
    const [processing, setProcessing] = useState(false);
    const [purpose, setPurpose] = useState(preferences.purpose ?? '');
    const named = t.refused.purposes;
    const offered = purposes.state === 'read' ? purposes.value : [];
    // A chosen purpose travels with every request, so it is shown also when the CDR offers it no more.
    const known = purpose === '' || offered.some(({ code }) => code === purpose);
    const items = [
        { value: '', label: t.preferences.noPurpose },
        ...[...offered, ...(known ? [] : [{ code: purpose, display: null }])].map(({ code, display }) => ({
            value: code,
            label: named[code] ?? display ?? code,
        })),
    ];
    const zones = Intl.supportedValuesOf('timeZone');
    const initial: PreferenceValues = {
        theme,
        density: preferences.density,
        language: preferences.language ?? locale,
        dateFormat: preferences.dateFormat,
        timeZone: preferences.timeZone ?? site.time_zone,
        singleKeyShortcuts: preferences.singleKeyShortcuts,
    };
    const submit = (values: PreferenceValues) => {
        setTheme(values.theme);
        router.put(
            '/preferences',
            {
                language: values.language,
                density: values.density,
                dateFormat: values.dateFormat,
                timeZone: values.timeZone === site.time_zone ? null : values.timeZone,
                singleKeyShortcuts: values.singleKeyShortcuts,
                purpose: purpose === '' ? null : purpose,
            },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
            },
        );
    };
    return (
        <>
            <Head title={t.preferences.title} />
            <PreferencesPage
                initial={initial}
                kept="browser"
                onSubmit={submit}
                cancelHref="/"
                languages={languages}
                timeZones={[
                    { value: site.time_zone, label: fill(t.preferences.siteZone, { zone: site.time_zone }) },
                    ...zones.filter((zone) => zone !== site.time_zone).map((zone) => ({ value: zone, label: zone })),
                ]}
                shortcuts={everyShortcut(t.shortcuts)}
                processing={processing}
                sections={[
                    ...(items.length > 1 || purposes.state === 'failed'
                        ? [
                              {
                                  id: 'purpose',
                                  legend: t.preferences.purpose,
                                  content: (
                                      <div className="flex flex-col gap-2">
                                          <Select
                                              items={items}
                                              value={purpose}
                                              onValueChange={(value) => setPurpose(value ?? '')}
                                          >
                                              <SelectTrigger aria-label={t.preferences.purpose} className="w-full">
                                                  <SelectValue />
                                              </SelectTrigger>
                                              <SelectContent>
                                                  {items.map((item) => (
                                                      <SelectItem key={item.value} value={item.value}>
                                                          {item.label}
                                                      </SelectItem>
                                                  ))}
                                              </SelectContent>
                                          </Select>
                                          <p className="text-muted-foreground text-sm">{t.preferences.purposeLine}</p>
                                          {purposes.state === 'failed' ? (
                                              <FailureNote failure={purposes.failure} />
                                          ) : null}
                                      </div>
                                  ),
                              },
                          ]
                        : []),
                    {
                        id: 'access',
                        legend: t.nav.yourAccess,
                        content: (
                            <p className="text-muted-foreground text-sm">
                                {t.yourAccess.line}{' '}
                                <Link href="/your-access" className="text-primary underline underline-offset-4">
                                    {t.yourAccess.see}
                                </Link>
                            </p>
                        ),
                    },
                ]}
            />
        </>
    );
}

Preferences.layout = (): FrameProps => ({ crumbs: [{ nav: 'preferences' }] });
