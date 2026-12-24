// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    useFormat,
} from '@ferrohealth/ui';

import { DirectiveLines } from '@/components/DirectiveLines';
import { FoldedHeader, FoldedRow } from '@/components/FoldedRow';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { AccessDirective, Marking } from '@/types/view';

/**
 * What the controller set on the record: its confidentiality marking and the parties it keeps out.
 * The CDR leaves each out of its answer for a reader who may not see it, so the card draws what came
 * and is absent when neither did.
 */
export function ControllerSettings({
    marking,
    exclusions,
}: Readonly<{ marking: Marking | null; exclusions: readonly AccessDirective[] }>) {
    const t = useViewerMessages().access;
    const { moment } = useFormat();
    if (marking === null && exclusions.length === 0) return null;
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>{t.controllerTitle}</CardTitle>
                {marking === null ? null : (
                    <CardDescription>
                        {fill(marking.by === null ? t.marked : t.markedBy, {
                            level: t.levels[marking.level] ?? marking.level,
                            date: moment(marking.at),
                            name: marking.by ?? '',
                        })}
                        {marking.reason === null ? null : ` ${marking.reason}`}
                    </CardDescription>
                )}
            </CardHeader>
            {exclusions.length === 0 ? null : (
                <CardContent>
                    <Table>
                        <FoldedHeader name={t.exclusion} folded={[t.rule]} />
                        <TableBody>
                            {exclusions.map((exclusion, index) => (
                                <FoldedRow
                                    key={`${index} ${exclusion.name}`}
                                    name={exclusion.name}
                                    values={[{ label: t.rule, value: <DirectiveLines directive={exclusion} /> }]}
                                />
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            )}
        </Card>
    );
}
