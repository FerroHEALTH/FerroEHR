// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    CopyButton,
    DefinitionList,
    JsonBlock,
    PageHeader,
    PageTabs,
    SegmentedChoice,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, router } from '@inertiajs/react';
import { DownloadIcon } from 'lucide-react';
import { type KeyboardEvent, useRef, useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { templateHref } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Part, TemplateRow } from '@/types/view';

/** A range as text (`views::template::Span`). */
type Span = { min: string | null; max: string | null };

/** One node of the template in tree order (`views::template::Node`). */
type TemplateNode = {
    depth: number;
    name: string;
    rmType: string;
    occurrences: string;
    aqlPath: string;
    flatPath: string;
    archetype: boolean;
    leaf: boolean;
    units: string[];
    codes: string[];
    range: Span | null;
};

/** The facts of a web template (`views::template::WebFacts`). */
type WebFacts = { templateId: string; version: string | null; defaultLanguage: string | null; languages: string[] };

/** A template's source (`views::template::Source`). */
type Source = { format: 'opt' | 'adl2'; text: string; bytes: number; sha256: string };

/** The page's props (`views::template::TemplatePage`). */
type TemplatePage = {
    tab: 'tree' | 'web' | 'source';
    id: string;
    header: Part<TemplateRow>;
    nodes: Part<TemplateNode[]> | null;
    web: WebFacts | null;
    source: Part<Source> | null;
};

/** The text of a range, `min to max`, with an open end left out. */
function spanText(span: Span, to: string): string {
    if (span.min !== null && span.max !== null) return `${span.min} ${to} ${span.max}`;
    return span.min ?? span.max ?? '';
}

/** The tree of the template's nodes, a listbox whose arrow keys move the selection. */
function NodeTree({
    nodes,
    label,
    selected,
    onSelect,
}: Readonly<{ nodes: TemplateNode[]; label: string; selected: number; onSelect: (index: number) => void }>) {
    const list = useRef<HTMLUListElement>(null);
    const move = (index: number) => {
        const next = Math.max(0, Math.min(nodes.length - 1, index));
        onSelect(next);
        list.current?.querySelectorAll<HTMLElement>('[role=option]')[next]?.focus();
    };
    const keys = (event: KeyboardEvent) => {
        const step = { ArrowDown: selected + 1, ArrowUp: selected - 1, Home: 0, End: nodes.length - 1 }[event.key];
        if (step === undefined) return;
        event.preventDefault();
        move(step);
    };
    return (
        <ul ref={list} role="listbox" aria-label={label} className="flex flex-col gap-0.5" onKeyDown={keys}>
            {nodes.map((node, index) => (
                <li
                    key={node.flatPath}
                    role="option"
                    aria-selected={index === selected}
                    tabIndex={index === selected ? 0 : -1}
                    onClick={() => onSelect(index)}
                    style={{ paddingLeft: `${10 + node.depth * 22}px` }}
                    className="hover:bg-muted focus-visible:ring-ring/50 aria-selected:bg-muted flex h-8 cursor-pointer items-center gap-2 rounded-md pr-2 text-sm outline-none focus-visible:ring-[3px] aria-selected:font-medium"
                >
                    <span className="truncate">{node.name}</span>
                    <span className="text-muted-foreground font-mono text-xs">{node.rmType}</span>
                    <span className="text-muted-foreground ml-auto font-mono text-xs tabular-nums">
                        {node.occurrences}
                    </span>
                </li>
            ))}
        </ul>
    );
}

/**
 * A template's page: its header, and on its tabs the tree of its nodes with an inspector, its
 * web template's FLAT paths, and its source.
 */
export default function TemplatePageView({ template }: Readonly<{ template: TemplatePage }>) {
    const t = useViewerMessages().template;
    const { number, date } = useFormat();
    const [selected, setSelected] = useState(0);
    const { header, id, tab } = template;
    const row = header.state === 'read' ? header.value : null;

    const constraint = (node: TemplateNode) => {
        const parts = [
            node.units.length > 0 && node.range ? `${spanText(node.range, t.to)} ${node.units[0]}` : null,
            node.units.length > 0 && !node.range ? node.units.join(', ') : null,
            node.units.length === 0 && node.range ? spanText(node.range, t.to) : null,
            node.codes.length > 0 ? node.codes.join(', ') : null,
        ].filter((part): part is string => part !== null);
        return parts.length > 0 ? parts.join(' · ') : t.noConstraint;
    };
    const unitOrValues = (node: TemplateNode) => {
        if (node.units.length > 0) {
            const range = node.range ? `, ${spanText(node.range, t.to)}` : '';
            return `${node.units.join(', ')}${range}`;
        }
        if (node.codes.length > 0)
            return fill(node.codes.length === 1 ? t.code : t.codes, { count: number(node.codes.length) });
        if (node.rmType === 'DV_TEXT') return t.freeText;
        return node.range ? spanText(node.range, t.to) : '';
    };
    const line = row
        ? [
              row.concept,
              row.adl === '1.4' ? t.adl14 : t.adl2,
              row.archetypes === null ? null : fill(t.archetypes, { count: number(row.archetypes) }),
              row.compositions === null ? null : fill(t.compositions, { count: number(row.compositions) }),
              fill(t.uploaded, { date: date(row.uploaded) }),
          ]
              .filter((part) => part !== null)
              .join(' · ')
        : undefined;

    const nodesPart = template.nodes;
    const nodes = nodesPart?.state === 'read' ? nodesPart.value : [];
    const node = nodes[selected] ?? nodes[0];
    const onlyAdl14 = row?.adl === '2' && tab !== 'source';

    return (
        <>
            <Head title={id} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={id}
                    description={line}
                    primary={
                        row ? (
                            <a
                                href={templateHref(id, 'download')}
                                download
                                className={buttonVariants({ variant: 'outline' })}
                            >
                                <DownloadIcon aria-hidden="true" />
                                {row.adl === '1.4' ? t.downloadOpt : t.downloadSource}
                            </a>
                        ) : undefined
                    }
                />
                {header.state === 'failed' ? <FailureNote failure={header.failure} /> : null}
                <PageTabs
                    label={t.views}
                    tabs={[
                        { title: t.tree, href: templateHref(id), isActive: tab === 'tree' },
                        { title: t.web, href: templateHref(id, 'web'), isActive: tab === 'web' },
                        { title: t.source, href: templateHref(id, 'source'), isActive: tab === 'source' },
                    ]}
                />
                {onlyAdl14 ? <p className="text-muted-foreground text-sm">{t.adl2NoWeb}</p> : null}
                {nodesPart?.state === 'failed' ? <FailureNote failure={nodesPart.failure} /> : null}

                {tab === 'tree' && node ? (
                    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
                        <Card>
                            <CardContent>
                                <NodeTree
                                    nodes={nodes}
                                    label={t.treeLabel}
                                    selected={selected}
                                    onSelect={setSelected}
                                />
                            </CardContent>
                        </Card>
                        <Card className="self-start">
                            <CardHeader>
                                <CardTitle>{node.name}</CardTitle>
                                <p className="text-muted-foreground text-sm">
                                    {fill(t.nodeLine, { rm: node.rmType, occurrences: node.occurrences })}
                                </p>
                            </CardHeader>
                            <CardContent className="flex flex-col gap-4">
                                <DefinitionList
                                    items={[
                                        {
                                            id: 'aql',
                                            label: t.aqlPath,
                                            value: <code className="font-mono text-sm break-all">{node.aqlPath}</code>,
                                        },
                                        {
                                            id: 'flat',
                                            label: t.flatPath,
                                            value: <code className="font-mono text-sm break-all">{node.flatPath}</code>,
                                        },
                                        { id: 'constraint', label: t.constraint, value: constraint(node) },
                                    ]}
                                />
                                <div>
                                    <CopyButton text={node.aqlPath} label={t.copyPath} />
                                </div>
                            </CardContent>
                        </Card>
                    </div>
                ) : null}

                {tab === 'web' && template.web ? (
                    <>
                        <p className="text-muted-foreground text-sm">{t.webLine}</p>
                        <div className="grid gap-4 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                            <Card>
                                <CardContent>
                                    <Table>
                                        <TableCaption className="sr-only">{t.webCaption}</TableCaption>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.flatPath}</TableHead>
                                                <TableHead>{t.type}</TableHead>
                                                <TableHead>{t.occurs}</TableHead>
                                                <TableHead>{t.unitOrValues}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {nodes
                                                .filter((leaf) => leaf.leaf)
                                                .map((leaf) => (
                                                    <TableRow key={leaf.flatPath}>
                                                        <TableCell className="font-mono text-sm">
                                                            {leaf.flatPath}
                                                        </TableCell>
                                                        <TableCell className="font-mono text-xs">
                                                            {leaf.rmType}
                                                        </TableCell>
                                                        <TableCell className="tabular-nums">
                                                            {leaf.occurrences}
                                                        </TableCell>
                                                        <TableCell>{unitOrValues(leaf)}</TableCell>
                                                    </TableRow>
                                                ))}
                                        </TableBody>
                                    </Table>
                                </CardContent>
                            </Card>
                            <JsonBlock
                                label={t.json}
                                maxHeight="28rem"
                                text={JSON.stringify(
                                    {
                                        templateId: template.web.templateId,
                                        version: template.web.version,
                                        defaultLanguage: template.web.defaultLanguage,
                                        languages: template.web.languages,
                                        tree: {
                                            id: nodes[0]?.flatPath,
                                            rmType: nodes[0]?.rmType,
                                            archetypes: nodes.filter((archetype) => archetype.archetype).length,
                                        },
                                    },
                                    null,
                                    2,
                                )}
                            />
                        </div>
                    </>
                ) : null}

                {tab === 'source' && template.source ? (
                    template.source.state === 'failed' ? (
                        <FailureNote failure={template.source.failure} />
                    ) : (
                        <Card>
                            <CardHeader className="flex flex-row flex-wrap items-center gap-3">
                                {row?.adl === '1.4' ? (
                                    <SegmentedChoice
                                        label={t.format}
                                        name="format"
                                        choices={[
                                            { value: 'opt', label: t.opt },
                                            { value: 'adl2', label: t.adl2Source },
                                        ]}
                                        value={template.source.value.format}
                                        onChange={(format) =>
                                            router.get(templateHref(id, 'source'), format === 'opt' ? {} : { format })
                                        }
                                    />
                                ) : null}
                                <span className="text-muted-foreground mr-auto text-sm">
                                    {fill(t.sourceFacts, {
                                        size: number(Math.max(1, Math.round(template.source.value.bytes / 1024))),
                                        digest: `${template.source.value.sha256.slice(0, 4)}…${template.source.value.sha256.slice(-4)}`,
                                    })}
                                </span>
                                <CopyButton text={template.source.value.text} label={t.copySource} />
                            </CardHeader>
                            <CardContent>
                                <pre
                                    tabIndex={0}
                                    aria-label={t.source}
                                    className="bg-muted max-h-[36rem] overflow-auto rounded-md p-4 font-mono text-xs leading-relaxed"
                                >
                                    {template.source.value.text}
                                </pre>
                            </CardContent>
                        </Card>
                    )
                ) : null}
            </div>
        </>
    );
}

TemplatePageView.layout = (): FrameProps => ({
    crumbs: [{ nav: 'templates', href: '/templates' }, { nav: 'template' }],
});
