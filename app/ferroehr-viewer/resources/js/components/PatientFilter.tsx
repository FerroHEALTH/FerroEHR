// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
    Field,
    FieldLabel,
    Input,
} from '@ferrohealth/ui';
import { SearchIcon, UserIcon, XIcon } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { PatientCell, type Subject } from '@/components/PatientCell';
import { useViewerMessages } from '@/lang';
import { csrfToken } from '@/lib/session';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/** The patient of a row, as the patient list answers it (`views::patients::Person`). */
type Person = Extract<Subject, { state: 'known' }>['person'];

/** The patients a term finds, or how the search failed (`handlers::audit::Offers`). */
type Offers = { patients: { ehrId: string; person: Person }[]; failure: Failure | null };

/** The patients `term` finds; the term travels in the body. */
async function offers(term: string): Promise<Offers> {
    try {
        const answer = await fetch('/audit/patients', {
            method: 'POST',
            credentials: 'same-origin',
            headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: new URLSearchParams({ term }),
        });
        if (!answer.ok) return { patients: [], failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as Offers;
    } catch {
        return { patients: [], failure: { kind: 'unreachable', status: null } };
    }
}

/** What the filter's button says of `subject`: the patient's name, or why there is none. */
function useNamed(): (subject: Subject) => string {
    const t = useViewerMessages().audit;
    return (subject) => {
        if (subject.state === 'known') return subject.person.name ?? t.noCard;
        return subject.state === 'unlisted' ? t.unlisted : t.unread;
    };
}

/**
 * The filter that narrows a list to one patient: a search over the patient list, and the one chosen
 * from what it found. `chosen` is the patient it is narrowed to; `onChoose` gets the patient's
 * record, or null for everyone.
 */
export function PatientFilter({
    chosen,
    onChoose,
}: Readonly<{ chosen: Subject | null; onChoose: (ehrId: string | null) => void }>) {
    const t = useViewerMessages().audit;
    const failure = useViewerMessages().failure;
    const named = useNamed();
    const [open, setOpen] = useState(false);
    const [term, setTerm] = useState('');
    const [found, setFound] = useState<Offers | null>(null);
    const look = (event: FormEvent) => {
        event.preventDefault();
        if (term.trim() !== '') void offers(term.trim()).then(setFound);
    };
    const change = (next: boolean) => {
        setOpen(next);
        if (!next) {
            setTerm('');
            setFound(null);
        }
    };
    return (
        <>
            <Button type="button" variant="outline" size="sm" onClick={() => setOpen(true)}>
                <UserIcon aria-hidden="true" />
                {chosen ? fill(t.patientIs, { patient: named(chosen) }) : t.patient}
            </Button>
            {chosen ? (
                <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={t.everyPatient}
                    onClick={() => onChoose(null)}
                >
                    <XIcon aria-hidden="true" />
                </Button>
            ) : null}
            <Dialog open={open} onOpenChange={change}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>{t.choosePatient}</DialogTitle>
                        <DialogDescription>{t.choosePatientLine}</DialogDescription>
                    </DialogHeader>
                    <form onSubmit={look}>
                        <Field>
                            <FieldLabel htmlFor="audit-patient">{t.patient}</FieldLabel>
                            <div className="flex gap-2">
                                <Input
                                    id="audit-patient"
                                    type="search"
                                    autoComplete="off"
                                    value={term}
                                    onChange={(event) => setTerm(event.target.value)}
                                />
                                <Button type="submit" variant="outline" size="icon" aria-label={t.searchPatient}>
                                    <SearchIcon aria-hidden="true" />
                                </Button>
                            </div>
                        </Field>
                    </form>
                    <div role="status">
                        {found?.failure ? (
                            <p className="text-destructive text-sm">
                                {failure[found.failure.kind]}{' '}
                                {found.failure.status === null
                                    ? null
                                    : fill(failure.status ?? '', { status: found.failure.status })}
                            </p>
                        ) : found && found.patients.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.noPatient}</p>
                        ) : null}
                    </div>
                    {found && found.patients.length > 0 ? (
                        <ul className="flex flex-col gap-1" aria-label={t.patient}>
                            {found.patients.map(({ ehrId, person }) => (
                                <li key={ehrId}>
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        className="h-auto w-full justify-start text-left whitespace-normal"
                                        onClick={() => {
                                            change(false);
                                            onChoose(ehrId);
                                        }}
                                    >
                                        <PatientCell subject={{ state: 'known', person }} />
                                    </Button>
                                </li>
                            ))}
                        </ul>
                    ) : null}
                </DialogContent>
            </Dialog>
        </>
    );
}
