// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, KeyText } from '@ferrohealth/ui';
import { Fragment } from 'react';

import { useViewerMessages } from '@/lang';
import { useDirectiveWords } from '@/lib/access';
import { fill } from '@/lib/format';
import type { AccessDirective, ScopeFacet } from '@/types/view';

/** `text` with each of its words free to wrap at a dot or an underscore, as a long archetype id has to. */
export function RuleText({ text }: Readonly<{ text: string }>) {
    return (
        <span className="wrap-anywhere">
            {text.split(' ').map((word, index) => (
                <Fragment key={`${index} ${word}`}>
                    {index > 0 ? ' ' : null}
                    <KeyText text={word} />
                </Fragment>
            ))}
        </span>
    );
}

/** The scopes of a list, any one of which is enough, or `every` for a list that limits nothing. */
export function Scopes({ scopes, every }: Readonly<{ scopes: readonly ScopeFacet[][]; every: string }>) {
    const words = useDirectiveWords();
    return <RuleText text={words.scopes(scopes, every)} />;
}

/**
 * What an access directive says, a line for each part: whom it names, the operations, the data, the
 * purposes and the period it covers, and its exceptions. A part that limits nothing says so, and the
 * last line names what the directive holds and no page draws, so no rule reads wider or narrower
 * than it is.
 */
export function DirectiveLines({ directive }: Readonly<{ directive: AccessDirective }>) {
    const t = useViewerMessages().access;
    const words = useDirectiveWords();
    const lines = [
        { label: t.names, text: words.callers(directive) },
        { label: t.operations, text: words.operations(directive) },
        { label: t.covers, text: words.covers(directive) },
        { label: t.purposesLabel, text: words.purposes(directive) },
        { label: t.period, text: words.period(directive) },
        ...words.exceptions(directive).map((text) => ({ label: t.exceptions, text })),
        ...(directive.undrawn.length > 0 ? [{ label: t.undrawn, text: words.undrawn(directive) }] : []),
    ];
    return (
        <span className="flex min-w-0 flex-col gap-1">
            {lines.map(({ label, text }, index) => (
                <span key={`${index} ${label}`}>
                    <span className="text-muted-foreground">{label}: </span>
                    <RuleText text={text} />
                </span>
            ))}
        </span>
    );
}

/** The members of a record's access settings that the page does not draw, or nothing when it draws them all. */
export function UndrawnSettings({ members }: Readonly<{ members: readonly string[] }>) {
    const t = useViewerMessages().access;
    if (members.length === 0) return null;
    return (
        <Alert>
            <AlertTitle>{t.undrawnTitle}</AlertTitle>
            <AlertDescription>
                {fill(t.undrawnLine, { members: members.map((member) => t.attributes[member] ?? member).join(', ') })}
            </AlertDescription>
        </Alert>
    );
}
