// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, read, type Answer, type Asked, type Reply } from '../answer.ts';
import { isArchived } from '../archived.ts';
import { archivedRow } from './patients.cdr.ts';
import { noCareRelationship, REFUSED_EHR, restricted, RESTRICTED_EHR } from './status.cdr.ts';

/** An invented record whose status names a subject this CDR holds no person for, in no patient list. */
const NAMELESS_EHR = '3e7a9c52-6d18-4b0f-a2c4-9f5b1e8d7063';

/** Two invented records of persons whose name the CDR holds and cannot tell, in no patient list, by its reason. */
const UNTOLD: Record<string, string> = {
    '5b1d7e34-2c90-4a6e-8f13-c7d0a94e2615': 'several',
    '9c4f0a28-71be-4d53-b6a9-02e8d5f71b37': 'parts',
};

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
    if (id !== undefined && id in UNTOLD) {
        return json({
            ehr_id: id,
            is_queryable: true,
            is_modifiable: true,
            subject_id: `****${id.slice(-4)}`,
            subject_namespace: 'example.mrn',
            name_unknown: UNTOLD[id],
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
