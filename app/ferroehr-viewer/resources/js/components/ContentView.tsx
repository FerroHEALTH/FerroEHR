// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DefinitionList, StatusBadge } from '@ferrohealth/ui';
import type { ReactNode } from 'react';

import { StoredImage } from '@/components/StoredImage';
import { useViewerMessages } from '@/lang';
import type { Content, Entry, Line, Section } from '@/lib/rm';

/** The lines `lines` as the items of a definition list, their keys behind `of`. */
export function lineItems(lines: readonly Line[], of: string) {
    return lines.map((line, at) => ({
        id: `${of}-${at}`,
        label: line.label,
        value: (
            <span className="flex flex-col gap-0.5">
                <span className="whitespace-pre-line" title={line.stored}>
                    {line.value}
                </span>
                {line.notes.map((note, nth) => (
                    <span key={`${nth}-${note}`} className="text-muted-foreground text-xs">
                        {note}
                    </span>
                ))}
                {line.image === undefined ? null : <StoredImage uri={line.image} label={line.value} />}
            </span>
        ),
    }));
}

/** The level of the heading `depth` below the page's own two; the sixth is the last HTML has. */
export function levelAt(depth: number): 3 | 4 | 5 | 6 {
    return ([3, 4, 5] as const)[depth] ?? 6;
}

/** A section's heading, and what stands below it behind one line at the side. */
export function SectionFrame({
    title,
    depth,
    children,
}: Readonly<{ title: string; depth: number; children: ReactNode }>) {
    const Heading = `h${levelAt(depth)}` as const;
    return (
        <section data-slot="content-section" className="flex min-w-0 flex-col gap-4">
            <Heading className="text-lg font-semibold break-words">{title}</Heading>
            <div className="flex min-w-0 flex-col gap-6 border-l pl-3 sm:pl-4">{children}</div>
        </section>
    );
}

/** One entry: its name, what a reader must know first, and its values. */
function EntryView({ entry, at, depth }: Readonly<{ entry: Entry; at: string; depth: number }>) {
    const t = useViewerMessages().composition;
    const Heading = `h${levelAt(depth)}` as const;
    return (
        <section className="flex min-w-0 flex-col gap-2">
            <Heading className="text-base font-semibold">{entry.title || t.unnamed}</Heading>
            {entry.warnings?.map((warning) => (
                <p key={warning}>
                    <StatusBadge tone="warn">{warning}</StatusBadge>
                </p>
            ))}
            {entry.lines.length > 0 ? (
                <DefinitionList items={lineItems(entry.lines, at)} />
            ) : (
                <p className="text-muted-foreground text-sm">{t.empty}</p>
            )}
        </section>
    );
}

/** One section: the heading its author wrote, and what stands below it. */
function SectionView({ section, at, depth }: Readonly<{ section: Section; at: string; depth: number }>) {
    const t = useViewerMessages().composition;
    return (
        <SectionFrame title={section.title || t.unnamedSection} depth={depth}>
            {section.lines.length > 0 ? <DefinitionList items={lineItems(section.lines, at)} /> : null}
            {section.content.length > 0 ? (
                <ContentView content={section.content} at={at} depth={depth + 1} />
            ) : (
                <p className="text-muted-foreground text-sm">{t.emptySection}</p>
            )}
        </SectionFrame>
    );
}

/** The content of a composition as it is stored: each section with what its author filed under it. */
export function ContentView({
    content,
    at = 'content',
    depth = 0,
}: Readonly<{ content: readonly Content[]; at?: string; depth?: number }>) {
    return content.map((one, index) => {
        const here = `${at}-${index}`;
        return one.section ? (
            <SectionView key={here} section={one.section} at={here} depth={depth} />
        ) : (
            <EntryView key={here} entry={one.entry} at={here} depth={depth} />
        );
    });
}
