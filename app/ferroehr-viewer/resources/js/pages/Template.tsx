// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    Card,
    CardContent,
    CopyButton,
    DataTable,
    type DataTableColumn,
    type PageSize,
    JsonBlock,
    SegmentedChoice,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { BlocksIcon } from 'lucide-react';
import { Fragment, useState } from 'react';

import { ByCommand } from '@/components/ByCommand';
import { FailureNote } from '@/components/FailureNote';
import { NodeTree } from '@/components/NodeTree';
import { TemplateHeader } from '@/components/TemplateHeader';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { type Range, rangeText } from '@/lib/range';
import { buildHref, templateHref } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Part, TemplateRow } from '@/types/view';

/** One node of a template in tree order (`views::template::Node`). */
type TemplateNode = {
    depth: number;
    name: string;
    rmType: string;
    occurrences: string;
    aqlPath: string;
    flatPath: string;
    archetype: boolean;
    leaf: boolean;
    units: { code: string; range: Range | null }[];
    codes: string[];
    range: Range | null;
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

/** A path of the selected node, in a block of its own. */
function PathFact({ label, path }: Readonly<{ label: string; path: string }>) {
    return (
        <div className="flex flex-col gap-1">
            <dt className="text-muted-foreground text-xs">{label}</dt>
            <dd className="bg-muted rounded-md p-2 font-mono text-xs break-all">{path}</dd>
        </div>
    );
}

/** The FLAT path of every node a composition fills, a page at a time, with its type and constraint. */
function FlatPaths({
    leaves,
    constraint,
}: Readonly<{ leaves: TemplateNode[]; constraint: (leaf: TemplateNode) => string }>) {
    const t = useViewerMessages().template;
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const columns: DataTableColumn<TemplateNode>[] = [
        {
            id: 'path',
            header: t.flatPath,
            enableSorting: false,
            cell: ({ row }) => (
                <span className="font-mono text-sm">
                    {row.original.flatPath.split('/').map((step, index) => (
                        <Fragment key={index}>
                            {index > 0 ? (
                                <>
                                    /<wbr />
                                </>
                            ) : null}
                            {step}
                        </Fragment>
                    ))}
                </span>
            ),
        },
        {
            id: 'type',
            header: t.type,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => <span className="font-mono text-xs">{row.original.rmType}</span>,
        },
        {
            id: 'occurs',
            header: t.occurs,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{row.original.occurrences}</span>,
        },
        {
            id: 'constraint',
            header: t.unitOrValues,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => constraint(row.original),
        },
    ];
    return (
        <DataTable
            caption={t.webCaption}
            columns={columns}
            rows={leaves.slice(page.index * page.size, (page.index + 1) * page.size)}
            rowId={(leaf) => leaf.flatPath}
            page={{ ...page, total: leaves.length }}
            sorting={[]}
            onPageChange={setPage}
            onSortingChange={() => undefined}
            empty={<p className="text-muted-foreground text-sm">{t.noPaths}</p>}
        />
    );
}

/**
 * A template's page: its header, and on its tabs the tree of its nodes with an inspector, its
 * web template's FLAT paths, and its source.
 */
export default function TemplatePageView({ template }: Readonly<{ template: TemplatePage }>) {
    const t = useViewerMessages().template;
    const { number } = useFormat();
    const [selected, setSelected] = useState(0);
    const { header, id, tab } = template;
    const row = header.state === 'read' ? header.value : null;

    // Each unit has a range of its own, so each is written beside its own.
    const unitsOf = (node: TemplateNode) =>
        node.units.map(({ code, range }) => (range ? `${rangeText(range, t.to)} ${code}` : code)).join('; ');
    const constraint = (node: TemplateNode) => {
        const parts = [
            node.units.length > 0 ? unitsOf(node) : null,
            node.range ? rangeText(node.range, t.to) : null,
            node.codes.length > 0 ? node.codes.join(', ') : null,
        ].filter((part): part is string => part !== null);
        return parts.length > 0 ? parts.join(' · ') : t.noConstraint;
    };
    const unitOrValues = (node: TemplateNode) => {
        if (node.units.length > 0) return unitsOf(node);
        if (node.codes.length > 0)
            return fill(node.codes.length === 1 ? t.code : t.codes, { count: number(node.codes.length) });
        if (node.rmType === 'DV_TEXT') return t.freeText;
        return node.range ? rangeText(node.range, t.to) : '';
    };
    const nodesPart = template.nodes;
    const nodes = nodesPart?.state === 'read' ? nodesPart.value : [];
    const node = nodes[selected] ?? nodes[0];
    const onlyAdl14 = row?.adl === '2' && tab !== 'source';

    return (
        <>
            <Head title={id} />
            <div className="flex flex-col gap-6">
                <TemplateHeader id={id} header={header} tab={tab} />
                {tab === 'source' && row ? (
                    <ByCommand
                        line={t.byCommand}
                        commands={[
                            row.adl === '1.4'
                                ? 'ferroehr definitions delete-template'
                                : 'ferroehr definitions delete-artefact',
                        ]}
                    />
                ) : null}
                {onlyAdl14 ? <p className="text-muted-foreground text-sm">{t.adl2NoWeb}</p> : null}
                {nodesPart?.state === 'failed' ? <FailureNote failure={nodesPart.failure} /> : null}
                {tab === 'tree' && node ? (
                    <div className="grid gap-4 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                        <Card className="py-2">
                            <CardContent className="px-2">
                                <NodeTree
                                    nodes={nodes.map((held) => ({
                                        key: held.flatPath,
                                        depth: held.depth,
                                        name: held.name,
                                        type: held.rmType,
                                        occurrences: held.occurrences,
                                    }))}
                                    label={t.treeLabel}
                                    selected={selected}
                                    onSelect={setSelected}
                                />
                            </CardContent>
                        </Card>
                        <section className="flex flex-col gap-4 self-start lg:sticky lg:top-4">
                            <div className="flex flex-col gap-1">
                                <h2 className="text-base font-semibold">{node.name}</h2>
                                <p className="text-muted-foreground text-sm">
                                    {fill(t.nodeLine, { rm: node.rmType, occurrences: node.occurrences })}
                                </p>
                            </div>
                            <dl className="flex flex-col gap-4">
                                <PathFact label={t.aqlPath} path={node.aqlPath} />
                                <PathFact label={t.flatPath} path={node.flatPath} />
                                <div className="flex flex-col gap-1">
                                    <dt className="text-muted-foreground text-xs">{t.constraint}</dt>
                                    <dd className="text-sm font-medium">{constraint(node)}</dd>
                                </div>
                            </dl>
                            <div className="flex flex-wrap gap-2">
                                <Link href={buildHref(id)} className={buttonVariants({ variant: 'outline' })}>
                                    <BlocksIcon aria-hidden="true" />
                                    {t.useInBuild}
                                </Link>
                                <CopyButton text={node.aqlPath} label={t.copyPath} />
                            </div>
                        </section>
                    </div>
                ) : null}
                {tab === 'web' && template.web ? (
                    <>
                        <p className="text-muted-foreground text-sm">{t.webLine}</p>
                        <div className="grid gap-4 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                            <FlatPaths leaves={nodes.filter((leaf) => leaf.leaf)} constraint={unitOrValues} />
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
                                            archetypes: row?.archetypes ?? undefined,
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
                        <div className="flex flex-col gap-3">
                            <div className="flex flex-wrap items-center gap-3">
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
                                <span className="text-muted-foreground ml-auto text-sm">
                                    {fill(t.sourceFacts, {
                                        size: number(Math.max(1, Math.round(template.source.value.bytes / 1024))),
                                        digest: `${template.source.value.sha256.slice(0, 4)}…${template.source.value.sha256.slice(-4)}`,
                                    })}
                                </span>
                                <CopyButton text={template.source.value.text} label={t.copySource} />
                            </div>
                            <pre
                                role="region"
                                tabIndex={0}
                                aria-label={t.source}
                                className="bg-card max-h-[44rem] overflow-auto rounded-xl border p-4 font-mono text-xs leading-relaxed shadow-xs"
                            >
                                {template.source.value.text}
                            </pre>
                        </div>
                    )
                ) : null}
            </div>
        </>
    );
}

TemplatePageView.layout = (props: { template: TemplatePage }): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'templates', href: '/templates' }, { title: props.template.id }],
});
