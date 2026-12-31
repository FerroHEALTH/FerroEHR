// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { whoText, type EntryWords } from '@/lib/rm';
import type { Writer } from '@/types/view';

/** The patient in a composer filter, beside the names; no name is empty. */
export const PATIENT = '';

/** Who composed a document: "The patient", "mother (Robin Sample)" or a name (RM 1.2.0 `COMPOSITION.composer`). */
export function writerText(writer: Writer | null, words: Pick<EntryWords, 'patient'>): string {
    if (writer === null) return '';
    return writer.patient ? words.patient : whoText(writer.relationship, writer.name);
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
    const words = useViewerMessages().values.entry;
    return {
        writer: (writer) => writerText(writer, words),
        choices: (names) => [
            { value: PATIENT, label: words.patient },
            ...names.map((name) => ({ value: name, label: name })),
        ],
    };
}
