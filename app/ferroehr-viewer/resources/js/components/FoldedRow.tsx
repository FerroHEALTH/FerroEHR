// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { TableCell, TableHead, TableHeader, TableRow } from '@ferrohealth/ui';
import type { ReactNode } from 'react';

/** One value of a folded row, by the name of its column; `oneLine` keeps a date or a count whole. */
export type FoldedValue = { label: string; value: ReactNode; oneLine?: boolean };

/**
 * The header of a table of folded rows: the name's column, the columns a phone folds under it, and
 * in `children` the heads of the columns that stay.
 */
export function FoldedHeader({
    name,
    folded,
    children,
}: Readonly<{ name: string; folded: readonly string[]; children?: ReactNode }>) {
    return (
        <TableHeader>
            <TableRow>
                <TableHead>{name}</TableHead>
                {folded.map((label) => (
                    <TableHead key={label} phone="under">
                        {label}
                    </TableHead>
                ))}
                {children}
            </TableRow>
        </TableHeader>
    );
}

/**
 * A row that a phone reads without scrolling sideways: each of `values` is a column on a wider
 * screen and a line under the name on a phone, there with its label in sight. A control is no
 * value, since it would be drawn twice: its cell goes in `children` and stays.
 */
export function FoldedRow({
    name,
    className = 'font-medium',
    values,
    children,
}: Readonly<{ name: ReactNode; className?: string; values: readonly FoldedValue[]; children?: ReactNode }>) {
    return (
        <TableRow>
            <TableCell
                className={className}
                under={values
                    .filter(({ value }) => value !== null && value !== '')
                    .map(({ label, value }) => ({
                        label,
                        value: (
                            <>
                                <span aria-hidden="true">{label}: </span>
                                {value}
                            </>
                        ),
                    }))}
            >
                {name}
            </TableCell>
            {values.map(({ label, value, oneLine }) => (
                <TableCell key={label} phone="under" oneLine={oneLine}>
                    {value}
                </TableCell>
            ))}
            {children}
        </TableRow>
    );
}
