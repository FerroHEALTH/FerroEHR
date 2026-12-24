// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button } from '@ferrohealth/ui';
import { PlusIcon } from 'lucide-react';
import { useState } from 'react';

import { AddMembership } from '@/components/AddMembership';
import { AddRelationship } from '@/components/AddRelationship';
import type { OfferedRoles } from '@/components/CareRoleField';
import { useViewerMessages } from '@/lang';
import { readCareRoles } from '@/lib/care';

/** What the Relationships tab adds to the party. */
export function RelationshipActions({
    header,
}: Readonly<{ header: { uid: string; kind: string; name: string | null } }>) {
    const t = useViewerMessages().party;
    const words = useViewerMessages().membership;
    const [adding, setAdding] = useState<'relationship' | 'membership' | null>(null);
    const [offered, setOffered] = useState<OfferedRoles>(null);
    const name = header.name ?? t.unnamed;
    // A membership joins a person to a care team or a unit, so no other kind of party takes one.
    const joins = ['PERSON', 'GROUP', 'ORGANISATION'].includes(header.kind);
    const enrol = () => {
        setAdding('membership');
        if (offered === null || offered.failure) void readCareRoles().then(setOffered);
    };
    return (
        <div className="flex flex-wrap justify-end gap-2">
            <Button variant={joins ? 'outline' : 'default'} onClick={() => setAdding('relationship')}>
                <PlusIcon aria-hidden="true" />
                {t.add.title}
            </Button>
            {joins ? (
                <Button onClick={enrol}>
                    <PlusIcon aria-hidden="true" />
                    {words.add}
                </Button>
            ) : null}
            <AddRelationship
                uid={header.uid}
                name={name}
                open={adding === 'relationship'}
                onOpenChange={(open) => setAdding(open ? 'relationship' : null)}
            />
            <AddMembership
                uid={header.uid}
                name={name}
                person={header.kind === 'PERSON'}
                offered={offered}
                open={adding === 'membership'}
                onOpenChange={(open) => setAdding(open ? 'membership' : null)}
            />
        </div>
    );
}
