// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    Field,
    FieldError,
    FieldGroup,
    FieldLabel,
    PageHeader,
    RadioGroup,
    RadioGroupItem,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    Textarea,
    useFormat,
} from '@ferrohealth/ui';
import { Head, router, useForm, usePage } from '@inertiajs/react';
import { RotateCcwIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One identity message the CDR refused (`cdr::identity::Refused`). */
type RefusedMessage = {
    messageId: string;
    reason: string;
    receivedAt: string;
    at: string;
    attempts: number;
    identities: number;
    splits: { identifiers: number; subjects: number }[];
};

/** The page's props (`handlers::identity::index`). */
type Props = { messages: Part<RefusedMessage[]> };

/** The dialog that settles one refused message with a decision and a reason. */
function SettleDialog({ id, onClose }: Readonly<{ id: string | null; onClose: () => void }>) {
    const t = useViewerMessages().serverIdentity;
    const form = useForm({ decision: 'discard', reason: '' });
    const submit = () =>
        form.post(`/server/identity/${id ?? ''}/settle`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onClose();
            },
        });
    return (
        <ConfirmDialog
            open={id !== null}
            onOpenChange={(open) => (open ? undefined : onClose())}
            title={t.settleTitle}
            description={t.settleLine}
            confirmLabel={t.confirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <Field>
                    <FieldLabel>{t.decision}</FieldLabel>
                    <RadioGroup
                        value={form.data.decision}
                        onValueChange={(value) => form.setData('decision', String(value))}
                    >
                        <Field orientation="horizontal">
                            <RadioGroupItem id="settle-discard" value="discard" />
                            <FieldLabel htmlFor="settle-discard">{t.discard}</FieldLabel>
                        </Field>
                        <Field orientation="horizontal">
                            <RadioGroupItem id="settle-lift" value="lift-splits" />
                            <FieldLabel htmlFor="settle-lift">{t.liftSplits}</FieldLabel>
                        </Field>
                    </RadioGroup>
                </Field>
                <Field data-invalid={form.errors.reason ? true : undefined}>
                    <FieldLabel htmlFor="settle-reason">{t.why}</FieldLabel>
                    <Textarea
                        id="settle-reason"
                        value={form.data.reason}
                        onChange={(event) => form.setData('reason', event.target.value)}
                        maxLength={1000}
                        required
                        aria-invalid={form.errors.reason ? true : undefined}
                    />
                    {form.errors.reason ? <FieldError>{t.whyError}</FieldError> : null}
                </Field>
            </FieldGroup>
        </ConfirmDialog>
    );
}

/**
 * The identity feed: each patient identity message from the master patient index the CDR refused, with
 * its refusal code, attempts and the splits it keeps as counts, and Retry and Settle. No identifier
 * value is shown: the CDR answers none.
 */
export default function Identity({ messages }: Readonly<Props>) {
    const t = useViewerMessages().serverIdentity;
    const { moment } = useFormat();
    const errors = usePage().props.errors as Partial<Record<string, string>>;
    const [settling, setSettling] = useState<string | null>(null);
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                {errors.cdr ? <RefusalAlert code={errors.cdr} /> : null}
                {messages.state === 'failed' ? (
                    <FailureNote failure={messages.failure} />
                ) : (
                    <Card>
                        <CardHeader>
                            <CardTitle className="flex items-center gap-2">
                                <span>{t.waiting}</span>
                                <StatusBadge tone={messages.value.length === 0 ? 'ok' : 'warn'}>
                                    {String(messages.value.length)}
                                </StatusBadge>
                            </CardTitle>
                        </CardHeader>
                        <CardContent>
                            {messages.value.length === 0 ? (
                                <p className="text-muted-foreground text-sm">{t.none}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.received}</TableHead>
                                            <TableHead phone="under">{t.reason}</TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.attempts}
                                            </TableHead>
                                            <TableHead phone="under">{t.splits}</TableHead>
                                            <TableHead>
                                                <span className="sr-only">{t.retry}</span>
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {messages.value.map((message) => {
                                            const splits = message.splits
                                                .map((split) => t.splitCount(split.identifiers, split.subjects))
                                                .join('; ');
                                            return (
                                                <TableRow key={message.messageId}>
                                                    <TableCell
                                                        under={[
                                                            { label: t.reason, value: <code>{message.reason}</code> },
                                                            {
                                                                label: t.attempts,
                                                                value: (
                                                                    <>
                                                                        <span aria-hidden="true">{t.attempts} </span>
                                                                        {message.attempts}
                                                                    </>
                                                                ),
                                                            },
                                                            { label: t.splits, value: splits },
                                                        ]}
                                                    >
                                                        {moment(message.receivedAt)}
                                                    </TableCell>
                                                    <TableCell phone="under">
                                                        <code className="font-mono text-xs">{message.reason}</code>
                                                    </TableCell>
                                                    <TableCell phone="under" className="text-right tabular-nums">
                                                        {message.attempts}
                                                    </TableCell>
                                                    <TableCell phone="under">{splits}</TableCell>
                                                    <TableCell className="text-right">
                                                        <div className="flex justify-end gap-2">
                                                            <Button
                                                                type="button"
                                                                size="sm"
                                                                variant="outline"
                                                                onClick={() =>
                                                                    router.post(
                                                                        `/server/identity/${message.messageId}/retry`,
                                                                        {},
                                                                        { preserveScroll: true },
                                                                    )
                                                                }
                                                            >
                                                                <RotateCcwIcon aria-hidden="true" />
                                                                {t.retry}
                                                            </Button>
                                                            <Button
                                                                type="button"
                                                                size="sm"
                                                                variant="outline"
                                                                onClick={() => setSettling(message.messageId)}
                                                            >
                                                                {t.settle}
                                                            </Button>
                                                        </div>
                                                    </TableCell>
                                                </TableRow>
                                            );
                                        })}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                )}
                <p className="text-muted-foreground text-sm">{t.note}</p>
            </div>
            <SettleDialog id={settling} onClose={() => setSettling(null)} />
        </>
    );
}

Identity.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverIdentity' }] });
