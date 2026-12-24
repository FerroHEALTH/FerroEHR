// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    StatCards,
    Table,
    TableBody,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import type { ReactNode } from 'react';

import { Codes } from '@/components/Codes';
import { FoldedHeader, FoldedRow } from '@/components/FoldedRow';
import { useViewerMessages } from '@/lang';
import { counted, fill, period } from '@/lib/format';
import type { Bound, Directive, Policy, Who } from '@/lib/policy';

/** A card with its title, its line and a table or the words for none. */
function Section({
    title,
    line,
    empty,
    children,
}: Readonly<{ title: string; line: string; empty: string | null; children: ReactNode }>) {
    return (
        <Card>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                <CardDescription>{line}</CardDescription>
            </CardHeader>
            <CardContent>
                {empty === null ? children : <p className="text-muted-foreground text-sm">{empty}</p>}
            </CardContent>
        </Card>
    );
}

/** Who a list of actor scopes admits, in words. */
export function useWho() {
    const t = useViewerMessages().accessPolicy;
    const { number } = useFormat();
    const locale = useLocale();
    return (scopes: Who) =>
        scopes.anyone
            ? t.anyone
            : [
                  ...scopes.named,
                  ...(scopes.parties > 0 ? [counted(locale, scopes.parties, t.parties, number(scopes.parties))] : []),
              ].join(', ');
}

/**
 * The members of one version of the `ACCESS_POLICY`: the care relationship rule, the grounds outside
 * it, the labels on kinds of data, the controller's directives and what the access log keeps and
 * withholds.
 */
export function PolicyMembers({ policy: value }: Readonly<{ policy: Policy }>) {
    const t = useViewerMessages().accessPolicy;
    const { moment, number } = useFormat();
    const locale = useLocale();
    const who = useWho();
    const list = (values: string[], none: string) => (values.length === 0 ? none : values.join(', '));
    const directives = (rows: Directive[]) => (
        <Table>
            <FoldedHeader name={t.directive} folded={[t.kind, t.effect, t.who, t.operations, t.emergencyOverride]} />
            <TableBody>
                {rows.map((row, index) => (
                    <FoldedRow
                        key={`${row.name}-${index}`}
                        name={row.name}
                        values={[
                            { label: t.kind, value: row.kind },
                            { label: t.effect, value: row.effect },
                            { label: t.who, value: who(row.who) },
                            { label: t.operations, value: list(row.operations, t.everyOperation) },
                            { label: t.emergencyOverride, value: row.emergencyOverride ? t.yes : t.no },
                        ]}
                    />
                ))}
            </TableBody>
        </Table>
    );

    const { care, logRetention } = value;
    const stats = [
        {
            id: 'version',
            label: t.version,
            value: value.number === null ? '' : number(value.number),
            line: fill(value.commit.committer ? t.committedBy : t.committed, {
                date: moment(value.commit.committed),
                name: value.commit.committer ?? '',
            }),
        },
        {
            id: 'care',
            label: t.care,
            value: care.required ? t.required : t.notRequired,
            line: care.grace ? fill(t.grace, { period: period(locale, care.grace) }) : t.noGrace,
        },
        {
            id: 'purpose',
            label: t.purpose,
            value: value.purposeRequired ? t.required : t.notRequired,
            line: t.purposeLine,
        },
    ];
    const bounds = (rows: Bound[]) =>
        rows.map((bound) => `${period(locale, bound.period)} (${bound.ground})`).join(', ');
    return (
        <>
            <StatCards stats={stats} />
            <Section title={t.groundsTitle} line={t.groundsLine} empty={null}>
                <Table>
                    <FoldedHeader name={t.ground} folded={[t.who, t.purposes]} />
                    <TableBody>
                        <FoldedRow
                            name={t.careGround}
                            values={[
                                { label: t.who, value: t.careWho },
                                { label: t.purposes, value: list(care.purposes, t.carePurposes) },
                            ]}
                        />
                        {value.grounds.map((ground, index) => (
                            <FoldedRow
                                key={`${ground.purposes.join()}-${index}`}
                                name={
                                    <span className="flex items-center gap-2">
                                        {ground.emergency ? t.emergency : t.justified}
                                        {ground.emergency ? <Badge variant="outline">{t.overrides}</Badge> : null}
                                    </span>
                                }
                                values={[
                                    { label: t.who, value: who(ground.who) },
                                    { label: t.purposes, value: list(ground.purposes, '') },
                                ]}
                            />
                        ))}
                    </TableBody>
                </Table>
                <p className="text-muted-foreground mt-3 text-sm">
                    {care.selfDeclared
                        ? fill(t.selfDeclared, { period: period(locale, care.selfDeclared) })
                        : t.noSelfDeclared}
                </p>
            </Section>
            <Section
                title={t.classificationsTitle}
                line={t.classificationsLine}
                empty={value.classifications.length === 0 ? t.noClassifications : null}
            >
                <Table>
                    <FoldedHeader name={t.classification} folded={[t.data, t.labels]} />
                    <TableBody>
                        {value.classifications.map((row, index) => (
                            <FoldedRow
                                key={`${row.name}-${index}`}
                                name={row.name}
                                values={[
                                    { label: t.data, value: <Codes codes={row.data} /> },
                                    { label: t.labels, value: list(row.labels, '') },
                                ]}
                            />
                        ))}
                    </TableBody>
                </Table>
                <p className="text-muted-foreground mt-3 text-sm">
                    {value.concealed.length === 0
                        ? t.noConcealed
                        : fill(t.concealed, { levels: value.concealed.join(', ') })}
                </p>
            </Section>
            <Section title={t.rulesTitle} line={t.rulesLine} empty={value.rules.length === 0 ? t.noRules : null}>
                {directives(value.rules)}
            </Section>
            <Section
                title={t.catalogueTitle}
                line={t.catalogueLine}
                empty={value.catalogue.length === 0 ? t.noCatalogue : null}
            >
                {directives(value.catalogue)}
            </Section>
            <Section
                title={t.logTitle}
                line={t.logLine}
                empty={value.logRestrictions.length === 0 ? t.noRestrictions : null}
            >
                <Table>
                    <FoldedHeader name={t.restriction} folded={[t.accessors, t.withheld, t.legalGround]} />
                    <TableBody>
                        {value.logRestrictions.map((row, index) => (
                            <FoldedRow
                                key={`${row.name}-${index}`}
                                name={row.name}
                                values={[
                                    { label: t.accessors, value: list(row.accessors, '') },
                                    { label: t.withheld, value: list(row.withheld, '') },
                                    { label: t.legalGround, value: list(row.grounds, '') },
                                ]}
                            />
                        ))}
                    </TableBody>
                </Table>
            </Section>
            <p className="text-muted-foreground text-sm">
                {logRetention?.period ? fill(t.logKept, { period: period(locale, logRetention.period) }) : t.logForever}
                {logRetention && logRetention.floors.length > 0
                    ? ` ${fill(t.floors, { bounds: bounds(logRetention.floors) })}`
                    : ''}
                {logRetention && logRetention.ceilings.length > 0
                    ? ` ${fill(t.ceilings, { bounds: bounds(logRetention.ceilings) })}`
                    : ''}
            </p>
        </>
    );
}
