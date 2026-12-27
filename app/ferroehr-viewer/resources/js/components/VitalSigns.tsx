// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardAction,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    StatusBadge,
    buttonVariants,
    useLocale,
} from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';

import { EmptyList } from '@/components/ArchivedNote';
import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { flagOf, writtenValue } from '@/lib/clinical';
import { durationWriter } from '@/lib/duration';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { magnitudeWriter } from '@/lib/magnitude';
import { latestFirst } from '@/lib/recorded';
import { useRecorded } from '@/lib/use-recorded';
import { summarisedText } from '@/lib/rm';
import type { Part, Reading, PatientRow } from '@/types/view';

/** One vital sign of the strip: its name, its value with its units and its flag. */
function Tile({ reading }: Readonly<{ reading: Reading }>) {
    const { summary: t, values } = useViewerMessages();
    const locale = useLocale();
    const write = magnitudeWriter(locale);
    const flag = flagOf(reading);
    // A value the record does not give is a dash, so that a diastolic pressure never stands alone.
    const first = writtenValue(reading, write) || '-';
    const value =
        reading.second === null
            ? first
            : `${first}/${writtenValue(
                  { value: reading.second, bound: reading.secondBound, precision: reading.secondPrecision },
                  write,
              )}`;
    // NOTE: openEHR-EHR-OBSERVATION.pulse_oximetry.v1 records SpO₂ as a percent DV_PROPORTION.
    const units = reading.vital === 'spo2' ? '%' : reading.units;
    return (
        <div className="flex min-w-0 flex-col gap-1">
            <dt className="text-muted-foreground text-sm">{t[reading.vital]}</dt>
            <dd className="flex flex-wrap items-baseline gap-x-1.5 gap-y-1">
                <span className="text-xl font-semibold tabular-nums">{value}</span>
                {units ? <span className="text-muted-foreground text-sm">{units}</span> : null}
                {flag === null ? null : <StatusBadge tone="warn">{flag === 'high' ? t.high : t.low}</StatusBadge>}
                <DraftNote draft={reading.draft} />
            </dd>
            {reading.summarised === null ? null : (
                <dd className="text-muted-foreground text-xs">
                    {summarisedText(reading.summarised, values.entry, durationWriter(locale))}
                </dd>
            )}
        </div>
    );
}

/**
 * The latest reading of each vital sign of a record, with the flag its normal status gives, the time
 * of the latest reading and the NEWS2 score when the record holds one.
 */
export function VitalSigns({
    ehrId,
    record,
    vitals,
}: Readonly<{ ehrId: string; record: Part<PatientRow>; vitals: Part<Reading[]> }>) {
    const t = useViewerMessages().summary;
    const { written } = useRecorded();
    const write = magnitudeWriter(useLocale());
    if (vitals.state === 'failed') {
        return (
            <Card className="min-w-0">
                <CardHeader>
                    <CardTitle>{t.vitals}</CardTitle>
                </CardHeader>
                <CardContent>
                    <FailureNote failure={vitals.failure} />
                </CardContent>
            </Card>
        );
    }
    const news2 = vitals.value.find((reading) => reading.vital === 'news2');
    const tiles = vitals.value.filter((reading) => reading.vital !== 'news2');
    const latest = vitals.value
        .map((reading) => reading.time)
        .filter((time): time is string => time !== null)
        .sort(latestFirst)[0];
    const description = [
        latest ? written(latest) : null,
        news2?.value ? fill(t.news2, { score: writtenValue(news2, write) }) : null,
    ].filter((part): part is string => part !== null);
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>{t.vitals}</CardTitle>
                {description.length > 0 ? <CardDescription>{description.join(' · ')}</CardDescription> : null}
                <CardAction>
                    <Link
                        href={recordHref(ehrId, 'results')}
                        className={buttonVariants({ variant: 'ghost', size: 'sm' })}
                    >
                        {t.trends}
                    </Link>
                </CardAction>
            </CardHeader>
            <CardContent>
                {tiles.length === 0 ? (
                    <EmptyList record={record} none={t.noVitals} />
                ) : (
                    <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3">
                        {tiles.map((reading) => (
                            <Tile key={reading.vital} reading={reading} />
                        ))}
                    </dl>
                )}
            </CardContent>
        </Card>
    );
}
