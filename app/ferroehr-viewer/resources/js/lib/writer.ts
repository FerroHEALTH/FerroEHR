// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { whoText, type EntryWords } from '@/lib/rm';
import type { Writer } from '@/types/view';

/** The patient in a composer filter, beside the names; no name is empty. */
export const PATIENT = '';

/** The words of a document's composer: the patient, and by class a party the document only refers to. */
type WriterWords = Pick<EntryWords, 'patient'> & { references: Readonly<Record<string, string>> };

/**
 * Who composed a document: "The patient", "mother (Robin Sample)", a name, or the kind of the party it
 * refers to without one (RM 1.2.0 `COMPOSITION.composer`).
 */
export function writerText(writer: Writer | null, words: WriterWords): string {
    if (writer === null) return '';
    if (writer.patient) return words.patient;
    const who = whoText(writer.relationship, writer.name);
    if (who !== '' || writer.reference === null) return who;
    return words.references[writer.reference] ?? writer.reference;
}

/** What a composer filter picked, as a page posts it. */
export function askedOf(picked: readonly string[]): { composer: string[]; patient: boolean } {
    return { composer: picked.filter((name) => name !== PATIENT), patient: picked.includes(PATIENT) };
}

/** What a composer filter shows as picked. */
export function pickedOf({ composer, patient }: Readonly<{ composer: readonly string[]; patient: boolean }>): string[] {
    return patient ? [PATIENT, ...composer] : [...composer];
}

/** The words of a document's composer, and the choices of a filter: the patient, then the names. */
export function useWriter(): {
    writer: (writer: Writer | null) => string;
    choices: (names: readonly string[]) => { value: string; label: string }[];
} {
    const { values, composed } = useViewerMessages();
    const words = { patient: values.entry.patient, references: composed.references };
    return {
        writer: (writer) => writerText(writer, words),
        choices: (names) => [
            { value: PATIENT, label: words.patient },
            ...names.map((name) => ({ value: name, label: name })),
        ],
    };
}
