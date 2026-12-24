// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button, Field, FieldDescription, FieldError, FieldLabel, Input, PageHeader } from '@ferrohealth/ui';
import { Head, router } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { useViewerMessages } from '@/lang';

/**
 * The patients page of a user the CDR keeps the patient list from: an EHR id opens its record. The id
 * travels in a POST body. `asked` is what was searched for and is no EHR id.
 */
export function OpenById({ asked }: Readonly<{ asked: string }>) {
    const t = useViewerMessages().patients;
    const [id, setId] = useState(asked);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (id.trim() !== '') router.post('/patients', { q: id.trim() });
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.closed} />
                <form onSubmit={submit} noValidate className="flex max-w-xl flex-col gap-4">
                    <Field>
                        <FieldLabel htmlFor="ehr">{t.ehrId}</FieldLabel>
                        <Input
                            id="ehr"
                            autoComplete="off"
                            spellCheck={false}
                            className="font-mono"
                            aria-invalid={asked !== '' ? true : undefined}
                            aria-describedby="ehr-line"
                            value={id}
                            onChange={(event) => setId(event.target.value)}
                        />
                        <FieldDescription id="ehr-line">{t.byIdLine}</FieldDescription>
                        {asked !== '' ? <FieldError>{t.noId}</FieldError> : null}
                    </Field>
                    <div>
                        <Button type="submit">{t.open}</Button>
                    </div>
                </form>
            </div>
        </>
    );
}
