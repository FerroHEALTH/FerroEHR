// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { MaskedIdentifier, toast } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { revealSubject } from '@/lib/subject';
import type { PatientRow } from '@/types/view';

/**
 * A record's subject id masked to its last characters, with Reveal, which asks the server for the
 * whole id; the CDR logs the read. A refusal says so in a toast.
 */
export function SubjectMask({ record }: Readonly<{ record: PatientRow & { subjectLast: string } }>) {
    const t = useViewerMessages().record;
    const reveal = async () => {
        const subject = await revealSubject(record.ehrId);
        if (subject === null) toast(t.revealRefused);
        return subject;
    };
    return (
        <MaskedIdentifier
            last={record.subjectLast}
            label={fill(t.subjectLabel, { ehr: record.ehrId.slice(0, 8) })}
            reveal={reveal}
        />
    );
}
