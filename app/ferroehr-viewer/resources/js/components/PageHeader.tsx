// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { PageHeader as Header } from '@ferrohealth/ui';
import type { ComponentProps } from 'react';

import { useReach } from '@/lib/reach';

/** The actions of a record, a party or a definition that the CDR's ADMIN API alone does, by their id. */
const ADMINISTRATORS = ['archive', 'delete', 'rekey', 'restore'];

/**
 * The head of a page whose menu holds an administrator's actions, without those for anybody else. It goes
 * by the user's role alone, so a menu is the same on every record.
 */
export function PageHeader({ more, ...props }: Readonly<ComponentProps<typeof Header>>) {
    const { administrator } = useReach();
    return <Header {...props} more={more?.filter(({ id }) => administrator || !ADMINISTRATORS.includes(id))} />;
}
