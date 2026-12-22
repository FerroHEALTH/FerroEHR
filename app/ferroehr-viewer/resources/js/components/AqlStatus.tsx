// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { plural, useFormat, useLocale } from '@ferrohealth/ui';
import { CircleAlertIcon, CircleCheckIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import type { AqlChecked } from '@/types/view';

/** The line under the editor: valid with its parameters, or each place the text leaves the grammar. */
export function AqlStatus({ aql, checked }: Readonly<{ aql: string; checked: AqlChecked }>) {
    const t = useViewerMessages().query;
    const locale = useLocale();
    const { number } = useFormat();
    if (aql.trim() === '') return <p className="text-muted-foreground text-sm">{t.empty}</p>;
    if (checked.diagnostics.length === 0) {
        const names = checked.parameters.map((name) => `$${name}`).join(', ');
        return (
            <p className="flex items-center gap-2 text-sm" role="status">
                <CircleCheckIcon aria-hidden="true" className="size-4 text-green-600 dark:text-green-500" />
                <span>
                    {t.valid}
                    {checked.parameters.length > 0
                        ? ` ${fill(plural(locale, checked.parameters.length, t.parametersNamed), { count: number(checked.parameters.length), names })}`
                        : ''}
                </span>
            </p>
        );
    }
    return (
        <div className="flex flex-col gap-1 text-sm" role="status">
            <p className="text-destructive flex items-center gap-2 font-medium">
                <CircleAlertIcon aria-hidden="true" className="size-4" />
                {counted(locale, checked.diagnostics.length, t.problems, number(checked.diagnostics.length))}
            </p>
            <ul className="flex flex-col gap-0.5 pl-6">
                {checked.diagnostics.map((diagnostic) => (
                    <li key={`${String(diagnostic.line)}:${String(diagnostic.column)}`}>
                        <span className="text-muted-foreground tabular-nums">
                            {fill(t.at, { line: diagnostic.line, column: diagnostic.column })}
                        </span>{' '}
                        {fill(t.faults[diagnostic.fault] ?? '', { found: diagnostic.found ?? '' })}
                    </li>
                ))}
            </ul>
        </div>
    );
}
