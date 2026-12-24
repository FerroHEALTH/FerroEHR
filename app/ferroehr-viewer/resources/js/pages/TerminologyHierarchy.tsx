// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldGroup,
    FieldLabel,
    Input,
    PageHeader,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { CodeSystemField } from '@/components/CodeSystemField';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { hierarchyHref } from '@/lib/terminology';
import type { FrameProps } from '@/types/global';
import type { Concept, Neighbour, Part } from '@/types/view';

/** The page's props (`views::terminology::Hierarchy`). */
type Hierarchy = {
    system: string;
    code: string;
    concept: Part<Concept> | null;
    test: { a: string; b: string; relation: Part<string> } | null;
};

/** The children shown before the rest is asked for. */
const FIRST = 8;

/** A concept between its parents and its children, each a step further. */
function Around({ system, concept }: Readonly<{ system: string; concept: Concept }>) {
    const t = useViewerMessages().hierarchy;
    const locale = useLocale();
    const { number } = useFormat();
    const [all, setAll] = useState(false);
    const children = all ? concept.children : concept.children.slice(0, FIRST);
    const rest = concept.children.length - children.length;
    const step = (neighbour: Neighbour, indent: string) => (
        <li key={neighbour.code} className={indent}>
            <Link
                href={hierarchyHref(system, neighbour.code)}
                className="hover:bg-muted flex min-h-9 flex-wrap items-center gap-x-3 rounded-md px-2.5 py-1 text-sm"
            >
                <span className="text-muted-foreground font-mono text-xs">{neighbour.code}</span>
                <span className="min-w-0 break-words">{neighbour.text ?? t.noText}</span>
            </Link>
        </li>
    );
    return (
        <Card>
            <CardHeader>
                <CardTitle>{fill(t.around, { code: concept.code })}</CardTitle>
            </CardHeader>
            <CardContent>
                <ul className="flex flex-col gap-px">
                    {concept.parents.length === 0 ? (
                        <li className="text-muted-foreground px-2.5 py-1 text-sm">{t.noParents}</li>
                    ) : (
                        concept.parents.map((parent) => step(parent, ''))
                    )}
                    <li aria-current="true" className="pl-5">
                        <p className="bg-accent flex min-h-9 flex-wrap items-center gap-x-3 rounded-md px-2.5 py-1 text-sm font-medium">
                            <span className="font-mono text-xs">{concept.code}</span>
                            <span className="min-w-0 break-words">{concept.text ?? t.noText}</span>
                        </p>
                    </li>
                    {concept.children.length === 0 ? (
                        <li className="text-muted-foreground px-2.5 py-1 pl-12 text-sm">{t.noChildren}</li>
                    ) : (
                        children.map((child) => step(child, 'pl-10'))
                    )}
                </ul>
                {rest > 0 ? (
                    <Button variant="ghost" size="sm" className="mt-1 ml-10" onClick={() => setAll(true)}>
                        {counted(locale, rest, t.more, number(rest))}
                    </Button>
                ) : null}
            </CardContent>
        </Card>
    );
}

/** A concept's place in its code system, and the subsumption test of two codes. */
export default function TerminologyHierarchy({ hierarchy }: Readonly<{ hierarchy: Hierarchy }>) {
    const t = useViewerMessages().hierarchy;
    const { concept, test } = hierarchy;
    const [system, setSystem] = useState(hierarchy.system);
    const [code, setCode] = useState(hierarchy.code);
    const [a, setA] = useState(test?.a ?? hierarchy.code);
    const [b, setB] = useState(test?.b ?? '');
    const answered = test !== null && test.a === a.trim() && test.b === b.trim() ? test : null;

    const visit = (query: { code: string; a: string; b: string }) =>
        router.get(
            '/terminology/hierarchy',
            {
                system: system.trim(),
                code: query.code === '' ? undefined : query.code,
                a: query.a === '' ? undefined : query.a,
                b: query.b === '' ? undefined : query.b,
            },
            { preserveState: true, preserveScroll: true },
        );

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <form
                    className="flex flex-wrap items-end gap-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        visit({ code: code.trim(), a: '', b: '' });
                    }}
                >
                    <CodeSystemField value={system} onChange={setSystem} />
                    <Field className="min-w-0 flex-1 sm:min-w-64">
                        <FieldLabel htmlFor="code">{t.code}</FieldLabel>
                        <Input
                            id="code"
                            className="font-mono"
                            value={code}
                            onChange={(event) => setCode(event.target.value)}
                            required
                        />
                    </Field>
                    <Button type="submit">{t.open}</Button>
                </form>
                <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                    <div className="min-w-0">
                        {concept?.state === 'read' ? (
                            <Around key={concept.value.code} system={hierarchy.system} concept={concept.value} />
                        ) : null}
                        {concept?.state === 'failed' ? <FailureNote failure={concept.failure} /> : null}
                    </div>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.test}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <form
                                onSubmit={(event) => {
                                    event.preventDefault();
                                    visit({ code: hierarchy.code, a: a.trim(), b: b.trim() });
                                }}
                            >
                                <FieldGroup>
                                    <Field>
                                        <FieldLabel htmlFor="code-a">{t.codeA}</FieldLabel>
                                        <Input
                                            id="code-a"
                                            className="font-mono"
                                            value={a}
                                            onChange={(event) => setA(event.target.value)}
                                            required
                                        />
                                    </Field>
                                    <Field>
                                        <FieldLabel htmlFor="code-b">{t.codeB}</FieldLabel>
                                        <Input
                                            id="code-b"
                                            className="font-mono"
                                            value={b}
                                            onChange={(event) => setB(event.target.value)}
                                            required
                                        />
                                    </Field>
                                    <Button type="submit" variant="outline">
                                        {t.run}
                                    </Button>
                                </FieldGroup>
                            </form>
                            <div role="status" className="mt-4 text-sm font-medium empty:hidden">
                                {answered?.relation.state === 'read' ? t.relations[answered.relation.value] : null}
                                {answered?.relation.state === 'failed' ? (
                                    <FailureNote failure={answered.relation.failure} />
                                ) : null}
                            </div>
                        </CardContent>
                    </Card>
                </div>
            </div>
        </>
    );
}

TerminologyHierarchy.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'terminology', href: '/terminology' }, { nav: 'hierarchy' }],
});
