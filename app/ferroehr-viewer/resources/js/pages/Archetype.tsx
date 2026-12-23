// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    PageHeader,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { DefinitionId } from '@/components/DefinitionId';
import { type Fact, FactGrid } from '@/components/FactGrid';
import { FailureNote } from '@/components/FailureNote';
import { NodeTree } from '@/components/NodeTree';
import { useViewerMessages } from '@/lang';
import { archetypeHref, lifecycleText, terminologyName } from '@/lib/archetype';
import { counted } from '@/lib/format';
import { type Range, rangeText } from '@/lib/range';
import { templateHref } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { ArchetypeRow, Part } from '@/types/view';

/** One node of the definition (`views::archetype::Node`). */
type Node = {
    depth: number;
    code: string;
    name: string;
    description: string;
    part: string | null;
    rmTypes: string[];
    occurrences: string | null;
    slot: boolean;
    repeats: string | null;
    units: string[];
    ranges: (Range & { unit: string | null })[];
    values: string[];
    bindings: { terminology: string; code: string }[];
};

/** What the archetype says of itself (`views::archetype::Description`). */
type Description = { purpose: string | null; author: string | null; languages: string[]; licence: string | null };

/** The page's props (`views::archetype::ArchetypePage`). */
type ArchetypePage = {
    id: string;
    header: Part<{ archetype: ArchetypeRow; templates: { id: string; compositions: number | null }[] }>;
    definition: Part<{ nodes: Node[]; description: Description }> | null;
};

/** The facts of `facts` that hold a value. */
function held(facts: (Omit<Fact, 'value'> & { value: string | null })[]): Fact[] {
    return facts.filter((fact) => fact.value !== null && fact.value !== '');
}

/**
 * An archetype's page: its definition as a tree of nodes with an inspector, the templates that use
 * it, and what it says of itself.
 */
export default function ArchetypePageView({ archetype }: Readonly<{ archetype: ArchetypePage }>) {
    const messages = useViewerMessages();
    const t = messages.archetype;
    const { number } = useFormat();
    const locale = useLocale();
    const [selected, setSelected] = useState(0);
    const { definition, header, id } = archetype;
    const read = header.state === 'read' ? header.value : null;
    const nodes = definition?.state === 'read' ? definition.value.nodes : [];
    const description = definition?.state === 'read' ? definition.value.description : null;
    const node = nodes[selected] ?? nodes[0];

    const nameOf = ({ depth, name, part }: Node) =>
        depth === 1 && part !== null && t.parts[part] ? `${t.parts[part]}: ${name}` : name;
    const rangesOf = ({ ranges, units }: Node) =>
        ranges
            .map((range) =>
                range.unit !== null && units.length > 1
                    ? `${range.unit}: ${rangeText(range, t.to)}`
                    : rangeText(range, t.to),
            )
            .join(' · ');
    const line = read
        ? [
              read.archetype.concept,
              `ADL ${read.archetype.adl}`,
              read.archetype.lifecycle
                  ? lifecycleText(read.archetype.lifecycle, messages.archetypes.states).toLocaleLowerCase(locale)
                  : null,
              counted(locale, read.templates.length, t.usedBy, number(read.templates.length)),
          ]
              .filter((part) => part !== null)
              .join(' · ')
        : undefined;

    return (
        <>
            <Head title={id} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={id}
                    description={line}
                    secondary={
                        read ? (
                            <a
                                href={archetypeHref(id, 'download')}
                                download
                                className={buttonVariants({ variant: 'outline' })}
                            >
                                <DownloadIcon aria-hidden="true" />
                                {t.download}
                            </a>
                        ) : undefined
                    }
                />
                {header.state === 'failed' ? <FailureNote failure={header.failure} /> : null}
                {definition?.state === 'failed' ? <FailureNote failure={definition.failure} /> : null}
                {node ? (
                    <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                        <Card className="gap-1 py-3">
                            <CardHeader className="px-5">
                                <CardTitle className="text-sm">
                                    <h2>{t.definition}</h2>
                                </CardTitle>
                            </CardHeader>
                            <CardContent className="px-2">
                                <NodeTree
                                    nodes={nodes.map((entry, index) => ({
                                        key: `${index}`,
                                        depth: entry.depth,
                                        code: entry.code,
                                        name: nameOf(entry),
                                        type: entry.rmTypes.join(', '),
                                    }))}
                                    label={t.treeLabel}
                                    selected={selected}
                                    onSelect={setSelected}
                                />
                            </CardContent>
                        </Card>
                        <Card className="lg:sticky lg:top-4">
                            <CardHeader>
                                <CardTitle>
                                    <h2>
                                        <span className="font-mono">{node.code}</span> {node.name}
                                    </h2>
                                </CardTitle>
                            </CardHeader>
                            <CardContent>
                                <FactGrid
                                    facts={held([
                                        { id: 'type', label: t.type, value: node.rmTypes.join(', ') },
                                        { id: 'occurs', label: t.occurs, value: node.occurrences },
                                        { id: 'units', label: t.units, value: node.units.join(', ') },
                                        { id: 'range', label: t.range, value: rangesOf(node) },
                                        { id: 'values', label: t.values, value: node.values.join(', ') },
                                        { id: 'slot', label: t.slot, value: node.slot ? t.slotLine : null },
                                        { id: 'repeats', label: t.repeats, value: node.repeats },
                                        { id: 'description', label: t.description, value: node.description },
                                        ...node.bindings.map((binding, index) => ({
                                            id: `binding ${index}`,
                                            label: terminologyName(binding.terminology),
                                            value: binding.code,
                                        })),
                                    ])}
                                />
                            </CardContent>
                        </Card>
                    </div>
                ) : null}
                <div className="flex flex-wrap items-start gap-6">
                    {read ? (
                        <section className="flex min-w-0 flex-[1_1_26rem] flex-col gap-2">
                            <h2 className="text-base font-semibold">{t.templates}</h2>
                            {read.templates.length > 0 ? (
                                <Card className="overflow-x-auto py-0">
                                    <Table>
                                        <TableCaption className="sr-only">{t.templates}</TableCaption>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.template}</TableHead>
                                                <TableHead>{t.compositions}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {read.templates.map((template) => (
                                                <TableRow key={template.id}>
                                                    <TableCell>
                                                        <Link
                                                            href={templateHref(template.id)}
                                                            className="font-medium underline underline-offset-4"
                                                        >
                                                            <DefinitionId id={template.id} />
                                                        </Link>
                                                    </TableCell>
                                                    <TableCell className="tabular-nums">
                                                        {template.compositions === null ? (
                                                            <span
                                                                className="text-muted-foreground"
                                                                title={t.unknownTitle}
                                                            >
                                                                {t.unknown}
                                                            </span>
                                                        ) : (
                                                            number(template.compositions)
                                                        )}
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                </Card>
                            ) : (
                                <p className="text-muted-foreground text-sm">{t.noTemplates}</p>
                            )}
                        </section>
                    ) : null}
                    {description ? (
                        <section className="flex min-w-0 flex-[1_1_26rem] flex-col gap-2">
                            <h2 className="text-base font-semibold">{t.description}</h2>
                            <FactGrid
                                facts={held([
                                    { id: 'purpose', label: t.purpose, value: description.purpose },
                                    { id: 'author', label: t.author, value: description.author },
                                    { id: 'languages', label: t.languages, value: description.languages.join(', ') },
                                    { id: 'licence', label: t.licence, value: description.licence },
                                ])}
                            />
                        </section>
                    ) : null}
                </div>
            </div>
        </>
    );
}

ArchetypePageView.layout = (props: { archetype: ArchetypePage }): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'archetypes', href: '/archetypes' }, { title: props.archetype.id }],
});
