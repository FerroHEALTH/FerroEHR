// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The parts of an ISO 8601 duration in their order, each with its `Intl` unit. */
const UNITS = ['year', 'month', 'week', 'day', 'hour', 'minute', 'second'] as const;

/** An ISO 8601 duration without a sign: years, months, weeks, days, hours, minutes and seconds. */
const DURATION =
    /^P(?:([\d.]+)Y)?(?:([\d.]+)M)?(?:([\d.]+)W)?(?:([\d.]+)D)?(?:T(?:([\d.]+)H)?(?:([\d.]+)M)?(?:([\d.]+)S)?)?$/;

/**
 * Writes an ISO 8601 duration in words of `locale`: "PT24H" is "24 hours". A text that is none, a
 * negative one among them, stays as it was recorded.
 */
export function durationWriter(locale: string): (duration: string) => string {
    return (duration) => {
        const parts = DURATION.exec(duration)?.slice(1) ?? [];
        const written = UNITS.flatMap((unit, index) => {
            const count = Number(parts[index]);
            return parts[index] === undefined || !Number.isFinite(count) || count === 0
                ? []
                : [new Intl.NumberFormat(locale, { style: 'unit', unit, unitDisplay: 'long' }).format(count)];
        });
        return written.length === 0 ? duration : written.join(' ');
    };
}
