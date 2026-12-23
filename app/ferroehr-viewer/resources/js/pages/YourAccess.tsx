// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    KeyText,
    PageHeader,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useLocale,
} from '@ferrohealth/ui';
import { Head, usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';

/** How the CDR's grammar reads a scope (`views::scope::Reading`). */
type Reading =
    | {
          kind: 'resource';
          whose: 'patient' | 'user' | 'system';
          family: 'template' | 'composition' | 'aql';
          pattern: string;
          every: boolean;
          acts: ('create' | 'read' | 'update' | 'delete' | 'search')[];
      }
    | { kind: 'launch' | 'launchPatient' | 'launchEpisode' | 'identity' | 'renewal' | 'unknown' };

/** The page's props (`handlers::your_access::show`). */
type Props = { scopes: { scope: string; reading: Reading }[] };

/** Who is signed in, how, and each scope of the session in words. It shows no token and asks the CDR nothing. */
export default function YourAccess({ scopes }: Readonly<Props>) {
    const messages = useViewerMessages();
    const t = messages.yourAccess;
    const { user } = usePage().props;
    const locale = useLocale();
    const words = (reading: Reading) => {
        if (reading.kind !== 'resource') return t.readings[reading.kind];
        const said = fill(t.resource[reading.family], {
            acts: new Intl.ListFormat(locale).format(reading.acts.map((act) => t.acts[act])),
            what: reading.every ? t.every[reading.family] : fill(t.some[reading.family], { pattern: reading.pattern }),
            whose: t.whose[reading.whose],
        });
        return `${said.charAt(0).toLocaleUpperCase(locale)}${said.slice(1)}.`;
    };
    const facts = [
        { term: t.name, value: user?.name ?? t.unnamed },
        { term: t.how, value: user ? messages.via[user.via] : '' },
        { term: t.decides, value: t.decidesLine },
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <Card>
                    <CardHeader>
                        <CardTitle>
                            <h2>{t.who}</h2>
                        </CardTitle>
                    </CardHeader>
                    <CardContent>
                        <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[10rem_1fr]">
                            {facts.map(({ term, value }) => (
                                <div key={term} className="contents">
                                    <dt className="text-muted-foreground">{term}</dt>
                                    <dd className="min-w-0 wrap-anywhere">{value}</dd>
                                </div>
                            ))}
                        </dl>
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>
                            <h2>{t.scopesTitle}</h2>
                        </CardTitle>
                        <CardDescription>{t.scopesLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        {scopes.length === 0 ? (
                            <p className="text-muted-foreground text-sm">
                                {user?.via === 'account' ? t.account : t.none}
                            </p>
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.meaning}</TableHead>
                                        <TableHead phone="under">{t.scope}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {scopes.map(({ scope, reading }) => (
                                        <TableRow key={scope}>
                                            <TableCell under={[{ label: t.scope, value: scope }]}>
                                                {words(reading)}
                                            </TableCell>
                                            <TableCell phone="under" className="font-mono text-xs">
                                                <KeyText text={scope} />
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
            </div>
        </>
    );
}

YourAccess.layout = (): FrameProps => ({ crumbs: [{ nav: 'yourAccess' }] });
