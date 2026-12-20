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
    useFormat,
} from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { flagOf } from '@/lib/clinical';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { Part, Reading } from '@/types/view';

/** A magnitude as the page's language writes it, or the text as it is when it is no number. */
function useMagnitude(): (value: string | null) => string {
    const { number } = useFormat();
    return (value) => {
        if (value === null) return '';
        const magnitude = Number(value);
        return Number.isFinite(magnitude) ? number(magnitude) : value;
    };
}

/** One vital sign of the strip: its name, its value with its units and its flag. */
function Tile({ reading }: Readonly<{ reading: Reading }>) {
    const t = useViewerMessages().summary;
    const magnitude = useMagnitude();
    const flag = flagOf(reading);
    const value =
        reading.second === null ? magnitude(reading.value) : `${magnitude(reading.value)}/${magnitude(reading.second)}`;
    // NOTE: openEHR-EHR-OBSERVATION.pulse_oximetry.v1 records SpO₂ as a percent DV_PROPORTION.
    const units = reading.vital === 'spo2' ? '%' : reading.units;
    return (
        <div className="flex min-w-0 flex-col gap-1">
            <dt className="text-muted-foreground text-sm">{t[reading.vital]}</dt>
            <dd className="flex flex-wrap items-baseline gap-x-1.5 gap-y-1">
                <span className="text-xl font-semibold tabular-nums">{value}</span>
                {units ? <span className="text-muted-foreground text-sm">{units}</span> : null}
                {flag === null ? null : <StatusBadge tone="warn">{flag === 'high' ? t.high : t.low}</StatusBadge>}
            </dd>
        </div>
    );
}

/**
 * The latest reading of each vital sign of a record, with the flag its normal status gives, the time
 * of the latest reading and the NEWS2 score when the record holds one.
 */
export function VitalSigns({ ehrId, vitals, now }: Readonly<{ ehrId: string; vitals: Part<Reading[]>; now: string }>) {
    const t = useViewerMessages().summary;
    const { recent } = useFormat();
    const magnitude = useMagnitude();
    if (vitals.state === 'failed') {
        return (
            <Card className="min-w-0">
                <CardHeader>
                    <CardTitle>
                        <h2>{t.vitals}</h2>
                    </CardTitle>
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
        .sort((a, b) => Date.parse(b) - Date.parse(a))[0];
    const description = [
        latest ? recent(latest, now) : null,
        news2?.value ? fill(t.news2, { score: magnitude(news2.value) }) : null,
    ].filter((part): part is string => part !== null);
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>
                    <h2>{t.vitals}</h2>
                </CardTitle>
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
                    <p className="text-muted-foreground text-sm">{t.noVitals}</p>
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
