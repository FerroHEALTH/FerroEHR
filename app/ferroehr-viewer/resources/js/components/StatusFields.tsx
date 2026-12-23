// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Field, FieldDescription, FieldError, FieldLabel, Input, SwitchField } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';

/** What a form changes of an EHR status; an empty subject keeps the stored id. */
export type StatusChange = { queryable: boolean; modifiable: boolean; namespace: string; subject: string };

/** The two switches of an EHR status, its subject's namespace and a new subject id. */
export function StatusFields({
    value,
    hasSubject,
    error,
    onChange,
}: Readonly<{
    value: StatusChange;
    /** Whether the stored status refers to a subject. */
    hasSubject: boolean;
    /** The code of a refused subject. */
    error?: string | undefined;
    onChange: (change: Partial<StatusChange>) => void;
}>) {
    const t = useViewerMessages().ehrStatus;
    const subjectError = error ? t.subjectErrors[error] : undefined;
    return (
        <>
            <SwitchField
                name="queryable"
                label={t.queryable}
                description={t.queryableLine}
                checked={value.queryable}
                onChange={(queryable) => onChange({ queryable })}
            />
            <SwitchField
                name="modifiable"
                label={t.modifiable}
                description={t.modifiableLine}
                checked={value.modifiable}
                onChange={(modifiable) => onChange({ modifiable })}
            />
            <Field>
                <FieldLabel htmlFor="namespace">{t.namespace}</FieldLabel>
                <Input
                    id="namespace"
                    className="font-mono"
                    autoComplete="off"
                    value={value.namespace}
                    onChange={(event) => onChange({ namespace: event.target.value })}
                />
            </Field>
            <Field data-invalid={subjectError ? true : undefined}>
                <FieldLabel htmlFor="subject">{t.subjectId}</FieldLabel>
                <Input
                    id="subject"
                    className="font-mono"
                    autoComplete="off"
                    placeholder={hasSubject ? t.subjectKept : undefined}
                    aria-invalid={subjectError ? true : undefined}
                    value={value.subject}
                    onChange={(event) => onChange({ subject: event.target.value })}
                />
                <FieldDescription>{t.subjectLine}</FieldDescription>
                {subjectError ? <FieldError>{subjectError}</FieldError> : null}
            </Field>
        </>
    );
}
