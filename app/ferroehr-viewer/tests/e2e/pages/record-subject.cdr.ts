// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, read, type Answer, type Asked, type Reply } from '../answer.ts';
import { isArchived } from '../archived.ts';
import { archivedRow } from './patients.cdr.ts';
import { noCareRelationship, REFUSED_EHR, restricted, RESTRICTED_EHR } from './status.cdr.ts';

/** An invented record whose status names a subject this CDR holds no person for, in no patient list. */
const NAMELESS_EHR = '3e7a9c52-6d18-4b0f-a2c4-9f5b1e8d7063';

/** Whom the EHR `asked` names is about, refused where the read of its status is; no count and no commit time. */
function subject({ parts, purpose, reason }: Asked): Reply {
    const id = parts[0];
    if (id === RESTRICTED_EHR) return restricted;
    if (id === REFUSED_EHR && (purpose !== 'TREAT' || reason === '')) return noCareRelationship;
    if (id === NAMELESS_EHR) {
        return json({
            ehr_id: id,
            is_queryable: true,
            is_modifiable: true,
            subject_id: '****7063',
            subject_namespace: 'example.pseudonym',
        });
    }
    const { patients } = read<{ patients: Record<string, unknown>[] }>('patients.json');
    const found = isArchived(id) ? { ...archivedRow, ehr_id: id } : patients.find((one) => one.ehr_id === id);
    if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
    const {
        compositions: _count,
        last_committed: _last,
        time_created: _created,
        person_archived_at: _person,
        ...shown
    } = found as Record<string, unknown>;
    return json(shown);
}

/** Whom a record is about. */
export const answers: Answer[] = [get(/extensions\/v1\/ehr\/([0-9a-f-]+)\/subject/, subject)];
