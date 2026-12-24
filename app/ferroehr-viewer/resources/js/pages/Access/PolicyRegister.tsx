// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    Badge,
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    Field,
    FieldError,
    FieldLabel,
    PageHeader,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    Textarea,
    useFormat,
    type Definition,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** A register, by the name in its address. */
type Register = 'audit-categories' | 'access-delay';

/** One version of a register (`views::policy_registers::CommittedVersion`). */
type Version = { version: number; committer: string | null; committed: string | null; document: string };

/** The access delay's document (`policy_register::access_delay::AccessDelayRegister` of the CDR). */
type Delay = { enabled: boolean; categories: string[]; max_delay: string | null };

/** What the category map gives one template or archetype: its categories, or the word `none`. */
type Mapped = Record<string, string[] | string>;

/** The audit category map's document (`system_log::categories::CategoryMapConfig` of the CDR). */
type CategoryMap = { shipped_map: boolean; national: string[]; templates: Mapped; archetypes: Mapped };

/** The page's props (`handlers::policy_registers::show`). */
type Props = { register: Register; versions: Part<Version[]> };

/** `texts`, one to a line, or the word for none. */
function Lines({ texts, none }: Readonly<{ texts: readonly string[]; none: string }>) {
    return texts.length === 0 ? (
        none
    ) : (
        <ul className="flex flex-col gap-1">
            {texts.map((text) => (
                <li key={text} className="wrap-anywhere">
                    {text}
                </li>
            ))}
        </ul>
    );
}

/** The fields of the register's document. */
function Fields({ register, document }: Readonly<{ register: Register; document: string }>) {
    const t = useViewerMessages().policyRegister;
    const mapped = (map: Mapped) =>
        Object.entries(map).map(([id, categories]) =>
            typeof categories === 'string' || categories.length === 0
                ? `${id}: ${t.noCategory}`
                : `${id}: ${categories.join(', ')}`,
        );
    const delay = (held: Delay): Definition[] => [
        { id: 'enabled', label: t.enabled, value: held.enabled ? t.on : t.off },
        { id: 'categories', label: t.categories, value: <Lines texts={held.categories} none={t.none} /> },
        { id: 'max-delay', label: t.maxDelay, value: held.max_delay ?? t.none },
    ];
    const map = (held: CategoryMap): Definition[] => [
        { id: 'shipped', label: t.shipped, value: held.shipped_map ? t.shippedOn : t.off },
        { id: 'national', label: t.national, value: <Lines texts={held.national} none={t.none} /> },
        { id: 'templates', label: t.templates, value: <Lines texts={mapped(held.templates)} none={t.none} /> },
        { id: 'archetypes', label: t.archetypes, value: <Lines texts={mapped(held.archetypes)} none={t.none} /> },
    ];
    return (
        <DefinitionList
            items={
                register === 'access-delay'
                    ? delay(JSON.parse(document) as Delay)
                    : map(JSON.parse(document) as CategoryMap)
            }
        />
    );
}

/** The editor of the whole document, over the version it was opened from; `newest` is the one it may start again from. */
function Editor({ register, newest, onClose }: Readonly<{ register: Register; newest: Version; onClose: () => void }>) {
    const t = useViewerMessages().policyRegister;
    const drawn = (version: Version) => ({
        version: version.version,
        document: JSON.stringify(JSON.parse(version.document), null, 2),
    });
    const form = useForm(drawn(newest));
    const errors: Partial<Record<string, string>> = form.errors;
    const words = errors.stale ?? errors.refused;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(`/access-policy/${register}`, { preserveScroll: true, onSuccess: onClose });
    };
    return (
        <Card>
            <CardHeader>
                <CardTitle>
                    <h2>{t.document}</h2>
                </CardTitle>
                <CardDescription id="register-line">
                    {fill(t.documentLine, { number: form.data.version })}
                </CardDescription>
            </CardHeader>
            <CardContent>
                <form onSubmit={submit} className="flex flex-col gap-4">
                    <RefusalAlert code={errors.cdr} />
                    {words ? (
                        <Alert variant="destructive">
                            <AlertTitle>{errors.stale ? t.stale : t.refused}</AlertTitle>
                            <AlertDescription className="wrap-anywhere">
                                <p lang="en">{words}</p>
                                {errors.stale ? (
                                    <Button
                                        type="button"
                                        variant="outline"
                                        size="sm"
                                        onClick={() => {
                                            form.clearErrors();
                                            form.setData(drawn(newest));
                                        }}
                                    >
                                        {fill(t.again, { number: newest.version })}
                                    </Button>
                                ) : null}
                            </AlertDescription>
                        </Alert>
                    ) : null}
                    <Field data-invalid={errors.document ? true : undefined}>
                        <FieldLabel htmlFor="register-document">{t.document}</FieldLabel>
                        <Textarea
                            id="register-document"
                            className="min-h-80 font-mono text-xs"
                            spellCheck={false}
                            value={form.data.document}
                            onChange={(event) => form.setData('document', event.target.value)}
                            required
                            aria-describedby="register-line"
                            aria-invalid={errors.document ? true : undefined}
                        />
                        {errors.document ? <FieldError>{t.json}</FieldError> : null}
                    </Field>
                    <div className="flex flex-wrap gap-2">
                        <Button type="submit" disabled={form.processing}>
                            {t.save}
                        </Button>
                        <Button type="button" variant="outline" onClick={onClose}>
                            {t.cancel}
                        </Button>
                    </div>
                </form>
            </CardContent>
        </Card>
    );
}

/**
 * One of the CDR's two policy registers: the fields of the version chosen, every version back to the
 * default, and the editor that replaces the whole document.
 */
export default function PolicyRegister({ register, versions }: Readonly<Props>) {
    const t = useViewerMessages().policyRegister;
    const { moment } = useFormat();
    const [chosen, setChosen] = useState<number | null>(null);
    const [editing, setEditing] = useState(false);
    const rows = versions.state === 'read' ? versions.value : [];
    const newest = rows[0];
    const shown = rows.find((row) => row.version === chosen) ?? newest;
    return (
        <>
            <Head title={t.titles[register]} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.titles[register]}
                    description={t.lines[register]}
                    primary={
                        newest && !editing ? (
                            <Button type="button" onClick={() => setEditing(true)}>
                                {t.edit}
                            </Button>
                        ) : undefined
                    }
                />
                {versions.state === 'failed' ? <FailureNote failure={versions.failure} /> : null}
                {newest && editing ? (
                    <Editor
                        register={register}
                        newest={newest}
                        onClose={() => {
                            setEditing(false);
                            setChosen(null);
                        }}
                    />
                ) : null}
                {shown ? (
                    <Card aria-live="polite">
                        <CardHeader>
                            <CardTitle>
                                <h2 className="flex items-center gap-2">
                                    {fill(t.numbered, { number: shown.version })}
                                    {shown === newest ? <Badge variant="secondary">{t.current}</Badge> : null}
                                </h2>
                            </CardTitle>
                            <CardDescription>
                                {shown.committed === null
                                    ? t.default
                                    : [moment(shown.committed), shown.committer].filter(Boolean).join(' · ')}
                            </CardDescription>
                        </CardHeader>
                        <CardContent>
                            <Fields register={register} document={shown.document} />
                        </CardContent>
                    </Card>
                ) : null}
                {rows.length > 0 ? (
                    <Card>
                        <CardHeader>
                            <CardTitle>
                                <h2>{t.versions}</h2>
                            </CardTitle>
                        </CardHeader>
                        <CardContent>
                            <Table>
                                <TableCaption className="sr-only">{t.versionsCaption}</TableCaption>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.version}</TableHead>
                                        <TableHead phone="under">{t.committed}</TableHead>
                                        <TableHead phone="under">{t.by}</TableHead>
                                        <TableHead>
                                            <span className="sr-only">{t.show}</span>
                                        </TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {rows.map((row) => {
                                        const committed = row.committed === null ? t.default : moment(row.committed);
                                        return (
                                            <TableRow key={row.version}>
                                                <TableCell
                                                    className="font-medium tabular-nums"
                                                    under={[
                                                        { label: t.committed, value: committed },
                                                        { label: t.by, value: row.committer ?? '' },
                                                    ]}
                                                >
                                                    {row.version}
                                                </TableCell>
                                                <TableCell phone="under">{committed}</TableCell>
                                                <TableCell phone="under">{row.committer}</TableCell>
                                                <TableCell className="text-right">
                                                    <Button
                                                        type="button"
                                                        variant="outline"
                                                        size="sm"
                                                        aria-pressed={row === shown}
                                                        aria-label={fill(t.showOf, { number: row.version })}
                                                        onClick={() => setChosen(row.version)}
                                                    >
                                                        {t.show}
                                                    </Button>
                                                </TableCell>
                                            </TableRow>
                                        );
                                    })}
                                </TableBody>
                            </Table>
                        </CardContent>
                    </Card>
                ) : null}
            </div>
        </>
    );
}

PolicyRegister.layout = ({ register }: Props): FrameProps => ({
    crumbs: [{ nav: 'accessPolicy' }, { nav: register === 'access-delay' ? 'accessDelay' : 'auditCategories' }],
});
