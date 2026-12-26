// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, type Answer, type Asked, type Reply } from '../answer.ts';
import { ARCHIVED_SINCE, isArchived } from '../archived.ts';
import { persons, records } from './patients.cdr.ts';
import { noCareRelationship, REFUSED_EHR, restricted, RESTRICTED_EHR } from './status.cdr.ts';

/** An invented record whose status names a subject this CDR holds no person for. */
const NAMELESS_EHR = '3e7a9c52-6d18-4b0f-a2c4-9f5b1e8d7063';

/** Two invented records of persons whose name the CDR holds and cannot tell, by its reason. */
const UNTOLD: Record<string, string> = {
    '5b1d7e34-2c90-4a6e-8f13-c7d0a94e2615': 'several',
    '9c4f0a28-71be-4d53-b6a9-02e8d5f71b37': 'parts',
};

/** An invented record that is not queryable, which AQL leaves out of every list. */
const NOT_QUERYABLE_EHR = 'f61a7d09-8e2b-4a3c-9d4f-1b6c0e8a5520';

/** The invented archived patient, whom AQL answers nothing of. */
const archived = {
    is_queryable: true,
    is_modifiable: true,
    subject_id: '****7711',
    subject_namespace: 'demographic',
    name: 'Quinn Archive',
    birth_date: '1949-05-17',
    sex: 'Female',
    archived_at: ARCHIVED_SINCE,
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
    if (id === NOT_QUERYABLE_EHR) {
        return json({
            ehr_id: id,
            is_queryable: false,
            is_modifiable: true,
            subject_id: '****6630',
            subject_namespace: 'example.mrn',
            name: 'Maximiliane-Charlotte van den Bergh-Oosterhuis de la Fontaine-Example',
            birth_date: '1948-09-30',
            sex: 'Male',
        });
    }
    if (isArchived(id)) return json({ ehr_id: id, ...archived });
    const found = records().rows.find(([ehr]) => ehr === id);
    if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
    const [ehr, , queryable, modifiable, subjectId, namespace] = found;
    const [person] =
        persons().rows.find(([one]) => one.details.items.some(({ value }) => value.id === subjectId)) ?? [];
    const detail = (node: string) => person?.details.items.find((item) => item.archetype_node_id === node)?.value.value;
    return json({
        ehr_id: ehr,
        is_queryable: queryable,
        is_modifiable: modifiable,
        subject_id: `****${subjectId.slice(-4)}`,
        subject_namespace: namespace,
        name: person?.identities[0]?.details.items[0]?.value.value,
        birth_date: detail('id4'),
        sex: detail('id5'),
    });
}

/** Whom a record is about. */
export const answers: Answer[] = [get(/extensions\/v1\/ehr\/([0-9a-f-]+)\/subject/, subject)];
