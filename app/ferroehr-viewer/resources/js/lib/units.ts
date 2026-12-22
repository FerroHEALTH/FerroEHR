// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/**
 * `rows` with each UCUM unit code written as the print symbol `symbols` holds for it, the CDR's
 * answer from the terminology server; a unit it holds none for keeps its code.
 */
export function withPrintSymbols<T extends { units: string | null }>(
    rows: readonly T[],
    symbols: Readonly<Record<string, string>>,
): T[] {
    return rows.map((row) => (row.units === null ? row : { ...row, units: symbols[row.units] ?? row.units }));
}
