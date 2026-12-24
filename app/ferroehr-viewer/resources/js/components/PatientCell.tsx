// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { dateWriter, useLocale, utcDay } from '@ferrohealth/ui';
import { Link, usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';

/** The patient a record names, as the patient list answers it (`views::audit::Subject`). */
export type Subject =
    | { state: 'none' }
    | {
          state: 'known';
          person: { name: string | null; birthDate: string | null; sex: string | null; subjectLast: string | null };
      }
    | { state: 'unlisted'; subjectLast: string | null }
    /** The record names the id and not the namespace that issued it, so it could be another's. */
    | { state: 'unplaced'; subjectLast: string | null }
    | { state: 'unread' };

/**
 * A patient in a table's cell: the name over the sex, the date of birth and the masked subject id.
 * The name links to the patient's record when `ehrId` names it.
 */
export function PatientCell({ subject, ehrId }: Readonly<{ subject: Subject; ehrId?: string | null }>) {
    const t = useViewerMessages().audit;
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A date of birth is a calendar day, so it is written in no time zone of its own.
    const born = dateWriter(locale, 'UTC', preferences.dateFormat);
    switch (subject.state) {
        case 'none':
            return null;
        case 'unlisted':
        case 'unplaced':
            return (
                <span className="text-muted-foreground flex flex-col">
                    <span>{t[subject.state]}</span>
                    {subject.subjectLast ? <span className="text-xs">{`•••• ${subject.subjectLast}`}</span> : null}
                </span>
            );
        case 'unread':
            return <span className="text-muted-foreground">{t.unread}</span>;
        case 'known': {
            const { name, birthDate, sex, subjectLast } = subject.person;
            const line = [
                sex,
                birthDate ? born.date(utcDay(birthDate)) : null,
                subjectLast ? `•••• ${subjectLast}` : null,
            ].filter(Boolean);
            const shown = name ?? t.noCard;
            return (
                <span className="flex flex-col">
                    {ehrId ? (
                        <Link href={recordHref(ehrId)} className="w-fit font-medium hover:underline">
                            {shown}
                        </Link>
                    ) : (
                        <span className="font-medium">{shown}</span>
                    )}
                    {line.length > 0 ? <span className="text-muted-foreground text-xs">{line.join(' · ')}</span> : null}
                </span>
            );
        }
    }
}
