// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Table, TableBody, TableCaption, TableCell, TableHead, TableHeader, TableRow } from '@ferrohealth/ui';

import { DefinitionId } from '@/components/DefinitionId';
import { ParsedId } from '@/components/ParsedId';
import { UploadForm } from '@/components/UploadForm';
import { useViewerMessages } from '@/lang';
import { previewTemplate } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Adl } from '@/types/view';

/** The template files the page takes. */
const KIND = {
    action: '/templates/upload',
    list: '/templates',
    endings: { '1.4': ['.opt', '.xml'], '2': ['.adlt', '.adl'] },
    media: { '1.4': 'application/xml', '2': 'text/plain' },
} as const;

/** The id a template file names and the archetypes it uses. */
function Preview({ text, adl, refused }: Readonly<{ text: string; adl: Adl; refused: boolean }>) {
    const t = useViewerMessages().templateUpload;
    const { templateId, archetypes } = previewTemplate(text, adl);
    return (
        <div className="flex flex-col gap-3">
            <ParsedId refused={refused} id={templateId} words={t} />
            {archetypes.length > 0 ? (
                <Table>
                    <TableCaption className="sr-only">{t.caption}</TableCaption>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.archetype}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {archetypes.map((archetype) => (
                            <TableRow key={archetype}>
                                <TableCell className="font-mono text-sm">
                                    <DefinitionId id={archetype} />
                                </TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            ) : null}
        </div>
    );
}

/**
 * The template upload: one operational template of the chosen release, previewed in the browser
 * with the archetypes it names, then uploaded to the CDR, which validates it.
 */
export default function TemplateUpload({ limit }: Readonly<{ limit: number }>) {
    const t = useViewerMessages().templateUpload;
    return (
        <UploadForm
            kind={KIND}
            limit={limit}
            words={t}
            steps={() => [t.howValidated, t.howAudited]}
            preview={(text, adl, refused) => <Preview refused={refused} text={text} adl={adl} />}
        />
    );
}

TemplateUpload.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'templates', href: '/templates' }, { nav: 'uploadTemplate' }],
});
