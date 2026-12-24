// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ChoiceField,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    ForbiddenPage,
    Input,
    Textarea,
    buttonVariants,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link, useForm, usePage } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Purpose } from '@/types/view';

/** The longest reason the CDR takes, in characters. */
const MOST = 1000;

/** What a refused record offers (`views::justification::Offer`). */
type Offer = { state: 'none' } | { state: 'state'; purposes: Purpose[]; tried: boolean } | { state: 'unavailable' };

/** The page's props (`http::middleware::readable_record`). */
type Props = { ehrId: string; refusal: string | null; offer: Offer };

/** The form that states a purpose and a reason, which hold for this record alone. */
function StateReason({ ehrId, purposes, tried }: Readonly<{ ehrId: string; purposes: Purpose[]; tried: boolean }>) {
    const t = useViewerMessages().refused;
    const { accessLog } = useReach();
    const { number } = useFormat();
    // No purpose is chosen beforehand: an emergency is one of them, and is declared on purpose or not at all.
    const form = useForm({ purpose: '', reason: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const length = Array.from(form.data.reason.trim()).length;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        // The form keeps its place with its errors; an opened record starts at the patient's name.
        form.post(`${recordHref(ehrId)}/justification`, {
            preserveScroll: (page) => page.component === 'Record/Refused',
        });
    };
    return (
        <Card className="mx-auto w-full max-w-xl">
            <CardHeader>
                <CardTitle>{t.formTitle}</CardTitle>
            </CardHeader>
            <CardContent>
                <form onSubmit={submit} noValidate>
                    <FieldGroup>
                        {tried ? (
                            <p role="alert" className="text-sm font-medium">
                                {t.tried}
                            </p>
                        ) : null}
                        <RefusalAlert code={errors.cdr} />
                        {purposes.length > 0 ? (
                            <ChoiceField
                                legend={t.purpose}
                                name="purpose"
                                choices={purposes.map(({ code, display }) => ({
                                    value: code,
                                    title: t.purposes[code] ?? display ?? code,
                                }))}
                                value={form.data.purpose}
                                onChange={(purpose) => form.setData('purpose', purpose)}
                            />
                        ) : (
                            <Field data-invalid={errors.purpose ? true : undefined}>
                                <FieldLabel htmlFor="purpose">{t.purpose}</FieldLabel>
                                <Input
                                    id="purpose"
                                    autoComplete="off"
                                    value={form.data.purpose}
                                    onChange={(event) => form.setData('purpose', event.target.value)}
                                />
                            </Field>
                        )}
                        {errors.purpose ? <FieldError>{t.purposeError}</FieldError> : null}
                        <Field data-invalid={errors.reason ? true : undefined}>
                            <FieldLabel htmlFor="reason">{t.reason}</FieldLabel>
                            <Textarea
                                id="reason"
                                rows={3}
                                autoComplete="off"
                                aria-invalid={errors.reason ? true : undefined}
                                aria-describedby="reason-line"
                                value={form.data.reason}
                                onChange={(event) => form.setData('reason', event.target.value)}
                            />
                            <FieldDescription id="reason-line">
                                {length > 0
                                    ? fill(t.reasonCount, { count: number(length), most: number(MOST) })
                                    : fill(t.reasonLine, { most: number(MOST) })}
                            </FieldDescription>
                            {errors.reason ? (
                                <FieldError>{fill(t.reasonError, { most: number(MOST) })}</FieldError>
                            ) : null}
                        </Field>
                        <div className="flex flex-wrap gap-2">
                            <Button type="submit" disabled={form.processing}>
                                {t.open}
                            </Button>
                            {accessLog ? (
                                <Link
                                    href={recordHref(ehrId, 'access-log')}
                                    className={buttonVariants({ variant: 'outline' })}
                                >
                                    {t.accessLog}
                                </Link>
                            ) : null}
                            <Link href="/patients" className={buttonVariants({ variant: 'ghost' })}>
                                {t.cancel}
                            </Link>
                        </div>
                    </FieldGroup>
                </form>
            </CardContent>
        </Card>
    );
}

/**
 * The page in place of a record the CDR refused the user (`http::middleware::readable_record`): why, by
 * the refusal's code, and that nothing of the record is shown. Where the access policy may admit the
 * access for a reason, the page asks for it. It draws no part of the record.
 */
export default function RecordRefused({ ehrId, refusal, offer }: Readonly<Props>) {
    const t = useViewerMessages().refused;
    const { requestId } = usePage().props;
    const reason = refusal === null ? undefined : t.reasons[refusal];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <ForbiddenPage
                    title={t.title}
                    description={[
                        reason,
                        t.line,
                        offer.state === 'state' ? t.offerLine : null,
                        offer.state === 'unavailable' ? t.unavailable : null,
                        refusal === null ? null : fill(t.code, { code: refusal }),
                    ]
                        .filter(Boolean)
                        .join(' ')}
                    requestId={requestId ?? undefined}
                    at={new Date().toISOString()}
                    back={{ label: t.back, href: '/patients' }}
                />
                {offer.state === 'state' ? (
                    <StateReason ehrId={ehrId} purposes={offer.purposes} tried={offer.tried} />
                ) : null}
            </div>
        </>
    );
}

RecordRefused.layout = (): FrameProps => ({
    crumbs: [{ nav: 'patients', href: '/patients' }, { nav: 'record' }],
});
