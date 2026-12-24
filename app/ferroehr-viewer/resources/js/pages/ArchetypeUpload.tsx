// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { FactGrid } from '@/components/FactGrid';
import { FailureNote } from '@/components/FailureNote';
import { ParsedId } from '@/components/ParsedId';
import { UploadForm } from '@/components/UploadForm';
import { useViewerMessages } from '@/lang';
import { lifecycleText, previewArchetype } from '@/lib/archetype';
import type { FrameProps } from '@/types/global';
import type { Adl, Part } from '@/types/view';

/** The archetype files the page takes. */
const KIND = {
    action: '/archetypes/upload',
    list: '/archetypes',
    endings: { '1.4': ['.adl'], '2': ['.adls'] },
    media: { '1.4': 'text/plain', '2': 'text/plain' },
} as const;

/** What an archetype file says of itself, and whether the CDR already stores its id. */
function Preview({
    text,
    adl,
    held,
    refused,
}: Readonly<{ text: string; adl: Adl; held: Part<string[]>; refused: boolean }>) {
    const messages = useViewerMessages();
    const t = messages.archetypeUpload;
    const read = previewArchetype(text);
    const id = read.archetypeId?.toLowerCase();
    const stored = held.state === 'read' && held.value.some((heldId) => heldId.toLowerCase() === id);
    return (
        <div className="flex flex-col gap-3 rounded-xl border p-4">
            <ParsedId refused={refused} id={read.archetypeId} words={t} />
            {read.archetypeId ? (
                <FactGrid
                    facts={[
                        { id: 'concept', label: t.concept, value: read.concept ?? t.notStated },
                        {
                            id: 'lifecycle',
                            label: t.lifecycle,
                            value: read.lifecycle
                                ? lifecycleText(read.lifecycle, messages.archetypes.states)
                                : t.notStated,
                        },
                        { id: 'parent', label: t.parent, value: read.parent ?? t.none },
                        { id: 'languages', label: t.languages, value: read.languages.join(', ') || t.notStated },
                    ]}
                />
            ) : null}
            {stored ? <p className="text-sm font-medium">{adl === '1.4' ? t.replaces : t.errors.held}</p> : null}
            {held.state === 'failed' ? <FailureNote failure={held.failure} /> : null}
        </div>
    );
}

/**
 * The archetype upload: one ADL source of the chosen release, previewed in the browser, then
 * uploaded to the CDR, which validates it.
 */
export default function ArchetypeUpload({ held, limit }: Readonly<{ held: Part<string[]>; limit: number }>) {
    const t = useViewerMessages().archetypeUpload;
    return (
        <UploadForm
            kind={KIND}
            limit={limit}
            words={t}
            steps={(adl) => [adl === '1.4' ? t.how14 : t.how2, t.howAudited]}
            preview={(text, adl, refused) => <Preview refused={refused} text={text} adl={adl} held={held} />}
        />
    );
}

ArchetypeUpload.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'archetypes', href: '/archetypes' }, { nav: 'uploadArchetype' }],
});
