// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    Card,
    CardContent,
    ConfirmDialog,
    CopyButton,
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
import { Head, Link, router, usePage } from '@inertiajs/react';
import { BlocksIcon, DownloadIcon, FileJsonIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { NodeTree } from '@/components/NodeTree';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { rangeText } from '@/lib/range';
import { buildHref, templateHref } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Part, TemplateNode, TemplateRow } from '@/types/view';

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

/**
 * A template's page: its header, and on its tabs the tree of its nodes with an inspector, its
 * web template's FLAT paths, and its source.
 */
export default function TemplatePageView({ template }: Readonly<{ template: TemplatePage }>) {
    const t = useViewerMessages().template;
    const { number, date } = useFormat();
    const [selected, setSelected] = useState(0);
    const [deleting, setDeleting] = useState(false);
    const [processing, setProcessing] = useState(false);
    const { errors } = usePage().props;
    const remove = () =>
        router.delete(templateHref(template.id), {
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                setDeleting(false);
            },
        });
    const { header, id, tab } = template;
    const row = header.state === 'read' ? header.value : null;

    const constraint = (node: TemplateNode) => {
        const parts = [
            node.units.length > 0 && node.range ? `${rangeText(node.range, t.to)} ${node.units[0]}` : null,
            node.units.length > 0 && !node.range ? node.units.join(', ') : null,
            node.units.length === 0 && node.range ? rangeText(node.range, t.to) : null,
            node.codes.length > 0 ? node.codes.join(', ') : null,
        ].filter((part): part is string => part !== null);
        return parts.length > 0 ? parts.join(' · ') : t.noConstraint;
    };
    const unitOrValues = (node: TemplateNode) => {
        if (node.units.length > 0) {
            const range = node.range ? `, ${rangeText(node.range, t.to)}` : '';
            return `${node.units.join(', ')}${range}`;
        }
        if (node.codes.length > 0)
            return fill(node.codes.length === 1 ? t.code : t.codes, { count: number(node.codes.length) });
        if (node.rmType === 'DV_TEXT') return t.freeText;
        return node.range ? rangeText(node.range, t.to) : '';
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
                <RefusalAlert code={errors.cdr} explain={t.deleteStatus} />
                <PageHeader
                    title={id}
                    description={line}
                    primary={
                        row?.adl === '1.4' ? (
                            <Link href={buildHref(id)} className={buttonVariants()}>
                                <BlocksIcon aria-hidden="true" />
                                {t.build}
                            </Link>
                        ) : undefined
                    }
                    secondary={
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
                    more={
                        row
                            ? [
                                  {
                                      id: 'example',
                                      label: t.example,
                                      icon: <FileJsonIcon aria-hidden="true" />,
                                      onSelect: () => window.location.assign(templateHref(id, 'example')),
                                  },
                                  {
                                      id: 'delete',
                                      label: t.delete,
                                      destructive: true,
                                      onSelect: () => setDeleting(true),
                                  },
                              ]
                            : undefined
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
                            <Card className="self-start overflow-x-auto py-0">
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
                                                    <TableCell className="font-mono text-sm">{leaf.flatPath}</TableCell>
                                                    <TableCell className="font-mono text-xs">{leaf.rmType}</TableCell>
                                                    <TableCell className="tabular-nums">{leaf.occurrences}</TableCell>
                                                    <TableCell>{unitOrValues(leaf)}</TableCell>
                                                </TableRow>
                                            ))}
                                    </TableBody>
                                </Table>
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
                <ConfirmDialog
                    open={deleting}
                    onOpenChange={setDeleting}
                    title={fill(t.deleteTitle, { id })}
                    description={t.deleteLine}
                    confirmLabel={t.deleteConfirm}
                    onConfirm={remove}
                    destructive
                    typeToConfirm={id}
                    typeToConfirmLabel={t.deleteType}
                    processing={processing}
                >
                    <p className="text-muted-foreground text-sm">{t.deleteRole}</p>
                </ConfirmDialog>
            </div>
        </>
    );
}

TemplatePageView.layout = (props: { template: TemplatePage }): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'templates', href: '/templates' }, { title: props.template.id }],
});
