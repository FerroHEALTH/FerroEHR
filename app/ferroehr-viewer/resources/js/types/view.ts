// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** How a read of the CDR failed (`cdr::Failure`): a kind and the status, never a body. */
export type Failure = {
    kind: 'forbidden' | 'refused' | 'unreachable' | 'unreadable';
    status: number | null;
};

/** One part of a page, read on its own (`views::part::Part`). */
export type Part<T> = { state: 'read'; value: T } | { state: 'failed'; failure: Failure };

/** Whether the CDR answers its status document (`CdrState`). */
export type CdrState = { state: 'up'; version: string } | { state: 'down' };

/** One EHR of the patient list, which is also a record's header (`views::patients::Row`). */
export type PatientRow = {
    ehrId: string;
    name: string | null;
    birthDate: string | null;
    sex: string | null;
    /** The last characters of the subject id; the server sends nothing more. */
    subjectLast: string | null;
    namespace: string | null;
    compositions: number;
    lastCommitted: string | null;
    queryable: boolean;
    modifiable: boolean;
};
