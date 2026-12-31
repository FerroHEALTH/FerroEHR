// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button, StatusBadge } from '@ferrohealth/ui';
import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { compositionHref } from '@/lib/ehr';
import type { Content, Line } from '@/lib/rm';
import { csrfToken } from '@/lib/session';
import type { Failure } from '@/types/view';

/** The version whose images are drawn, and the addresses of those the CDR stored it without. */
type Of = Readonly<{ ehrId: string; uid: string; missing: readonly string[] }>;

const Images = createContext<Of | null>(null);

/** Whether a line of `content` has an image the CDR keeps outside the document. */
function hasImage(content: readonly Content[]): boolean {
    const named = (lines: readonly Line[]) => lines.some((line) => line.image !== undefined);
    return content.some((item) =>
        item.section !== undefined
            ? named(item.section.lines) || hasImage(item.section.content)
            : named(item.entry.lines),
    );
}

/**
 * The images of the version `uid` below. Once the page stands, it asks which of them the CDR stored
 * the version without, and only for a document that has one.
 */
export function StoredImages({
    ehrId,
    uid,
    content,
    children,
}: Readonly<{ ehrId: string; uid: string; content: readonly Content[]; children: ReactNode }>) {
    const [missing, setMissing] = useState<readonly string[]>([]);
    const asks = hasImage(content);
    useEffect(() => {
        if (!asks) return;
        const leaving = new AbortController();
        void fetch(`${compositionHref(ehrId, uid)}/missing-images`, {
            headers: { accept: 'application/json' },
            cache: 'no-store',
            signal: leaving.signal,
        })
            .then((answer) => (answer.ok ? (answer.json() as Promise<string[]>) : []))
            .then(setMissing)
            // Each image still says it when it is opened.
            .catch(() => undefined);
        return () => leaving.abort();
    }, [asks, ehrId, uid]);
    return <Images value={{ ehrId, uid, missing }}>{children}</Images>;
}

/** What the CDR answered for an image (`handlers::composition::Image`). */
type Answer = Readonly<{ src: string | null; lost: boolean; failure: Failure | null }>;

/** Says that an image is missing, as a warning. */
function Missing() {
    const t = useViewerMessages().composition;
    return (
        <span className="flex flex-col items-start gap-1">
            <StatusBadge tone="warn">{t.imageMissing}</StatusBadge>
            <span className="text-sm">{t.imageMissingWhy}</span>
        </span>
    );
}

/** The image `uri`, which the page asks for when the reader opens it. */
export function StoredImage({ uri, label }: Readonly<{ uri: string; label: string }>) {
    const t = useViewerMessages().composition;
    const of = useContext(Images);
    const [answer, setAnswer] = useState<Answer | 'asked' | null>(null);
    if (of === null) return null;
    if (of.missing.includes(uri)) return <Missing />;
    const open = () => {
        setAnswer('asked');
        void fetch(`${compositionHref(of.ehrId, of.uid)}/image`, {
            method: 'POST',
            credentials: 'same-origin',
            headers: {
                accept: 'application/json',
                'content-type': 'application/json',
                'X-CSRF-TOKEN': csrfToken(),
            },
            body: JSON.stringify({ uri }),
        })
            .then((response) => (response.ok ? (response.json() as Promise<Answer>) : null))
            .catch(() => null)
            // No answer from the viewer itself says nothing about the image: the button is back.
            .then(setAnswer);
    };
    if (answer === null)
        return (
            <Button variant="outline" size="sm" className="self-start" onClick={open}>
                {t.showImage}
            </Button>
        );
    if (answer !== 'asked' && answer.failure !== null) return <FailureNote failure={answer.failure} />;
    if (answer !== 'asked' && answer.src !== null)
        return <img src={answer.src} alt={label} className="max-h-[32rem] max-w-full self-start object-contain" />;
    return (
        <span role="status" className="text-sm">
            {answer !== 'asked' && answer.lost ? <Missing /> : answer === 'asked' ? t.imageLoading : t.imageNotShown}
        </span>
    );
}
