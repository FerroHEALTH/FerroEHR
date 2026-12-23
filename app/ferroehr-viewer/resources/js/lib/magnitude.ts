// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** Writes a magnitude with the precision it was stated in, null when the record does not say. */
export type WriteMagnitude = (magnitude: number, precision: number | null) => string;

/** The decimals the shortest form of `magnitude` has: 1 for 7.5, 4 for 0.0004, 7 for 1e-7. */
function decimalsOf(magnitude: number): number {
    const [digits = '', exponent = '0'] = String(magnitude).split('e');
    return Math.max(0, (digits.split('.')[1] ?? '').length - Number(exponent));
}

/**
 * How many decimals `magnitude` is written with. `precision` (`DV_QUANTITY.precision`, RM 1.2.0) is
 * the number it was stated with, so 5 with precision 1 is "5.0"; -1 and none say nothing. A magnitude
 * that holds more than its precision keeps its digits: rounding would hide a part of the value.
 */
function decimalsFor(magnitude: number, precision: number | null): number {
    const held = decimalsOf(magnitude);
    if (precision === null || precision < 0) return Math.min(held, 100);
    const stated = Math.min(precision, 100);
    // A sum such as 5.300000000000001 is 5.3 in a float, and no more digits than that were measured.
    const same = Math.abs(magnitude - Number(magnitude.toFixed(stated))) <= Math.abs(magnitude) * 1e-12;
    return same ? stated : Math.min(held, 100);
}

/** Writes a magnitude with a decimal point and no grouping, as a document or a file holds it. */
export const plainMagnitude: WriteMagnitude = (magnitude, precision) =>
    magnitude.toFixed(decimalsFor(magnitude, precision));

/** Writes a magnitude in the language `locale`, with every decimal the value has. */
export function magnitudeWriter(locale: string): WriteMagnitude {
    return (magnitude, precision) => {
        const decimals = decimalsFor(magnitude, precision);
        return new Intl.NumberFormat(locale, {
            minimumFractionDigits: decimals,
            maximumFractionDigits: decimals,
        }).format(magnitude);
    };
}
