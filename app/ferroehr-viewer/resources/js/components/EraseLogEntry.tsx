// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    ConfirmDialog,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    useFormat,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/** The entry the dialog erases: its uid, its time and who accessed. */
export type Erasable = { uid: string; recorded: string; who: string };

/**
 * The confirmation before an access log entry is erased: which entry goes, what the log keeps, and
 * the provision of the law that orders it, which the CDR records as the ground. `search` is the
 * review's query, so the same page comes back.
 */
export function EraseLogEntry({
    entry,
    search,
    onClose,
}: Readonly<{ entry: Erasable; search: string; onClose: () => void }>) {
    const t = useViewerMessages().accessReview;
    const { moment } = useFormat();
    const form = useForm({ uid: entry.uid, law: '', provision: '', words: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const fields = [
        { name: 'law', label: t.law, line: t.lawLine, error: t.lawError, code: true },
        { name: 'provision', label: t.provision, line: t.provisionLine, error: t.provisionError, code: true },
        { name: 'words', label: t.words, line: t.wordsLine, error: t.wordsError, code: false },
    ] as const;
    return (
        <ConfirmDialog
            open
            onOpenChange={(open) => {
                if (!open) onClose();
            }}
            title={t.eraseTitle}
            description={fill(t.eraseLine, { date: moment(entry.recorded), who: entry.who })}
            confirmLabel={t.eraseConfirm}
            onConfirm={() => form.post(`/access-log/erase?${search}`, { preserveScroll: true, onSuccess: onClose })}
            destructive
            processing={form.processing}
        >
            <FieldGroup>
                <RefusalAlert code={errors.cdr} explain={t.eraseRefused} />
                {errors.uid ? <FieldError>{t.uidError}</FieldError> : null}
                {fields.map(({ name, label, line, error, code }) => (
                    <Field key={name} data-invalid={errors[name] ? true : undefined}>
                        <FieldLabel htmlFor={`erase-${name}`}>{label}</FieldLabel>
                        <Input
                            id={`erase-${name}`}
                            value={form.data[name]}
                            onChange={(event) => {
                                form.setData(name, event.target.value);
                                form.clearErrors(name);
                            }}
                            maxLength={500}
                            required
                            autoComplete="off"
                            spellCheck={!code}
                            className={code ? 'font-mono' : undefined}
                            aria-invalid={errors[name] ? true : undefined}
                            aria-describedby={`erase-${name}-line`}
                        />
                        <FieldDescription id={`erase-${name}-line`} className="wrap-anywhere">
                            {line}
                        </FieldDescription>
                        {errors[name] ? <FieldError>{error}</FieldError> : null}
                    </Field>
                ))}
            </FieldGroup>
        </ConfirmDialog>
    );
}
