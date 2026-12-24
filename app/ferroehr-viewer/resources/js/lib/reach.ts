// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { NavGroup } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';

/** What the user's role and scopes reach, as the CDR says it (`cdr::reach::Reach`). */
export type Reach = {
    /** They read clinical data at all. */
    records: boolean;
    administrator: boolean;
    /** They read an access log: every one, or their own record's. */
    accessLog: boolean;
    /** They reach the Demographic API. */
    parties: boolean;
    /** They store templates and archetypes. */
    definitions: boolean;
    /** The templates the access policy keeps them from writing, on every record. */
    barredTemplates: string[];
};

/** What is offered when the CDR did not say what the user reaches: everything, and it decides. */
const everything: Reach = {
    records: true,
    administrator: true,
    accessLog: true,
    parties: true,
    definitions: true,
    barredTemplates: [],
};

/**
 * What the user reaches. It rests on their role, their scopes and the policy, never on a record, so
 * what a page leaves out says nothing of the record it shows (EHDS Art. 8).
 */
export function useReach(): Reach {
    return usePage().props.reach ?? everything;
}

/** The pages the CDR answers to an administrator alone, each with the pages under it. */
const ADMINISTRATORS = [
    '/audit',
    '/access-log',
    '/access-policy',
    '/retention',
    '/server/identity',
    '/server/integrity',
    '/settings',
];

/** The page under an administrator's that anybody may open. */
const OPEN = ['/access-policy/grants'];

/** Whether `href` is `page` or under it. */
const at = (href: string, page: string) => href === page || href.startsWith(`${page}/`);

/** Whether the page at `href` always ends in a refusal for a user of `reach`. */
export function closed(href: string, reach: Reach): boolean {
    return (
        !reach.administrator && ADMINISTRATORS.some((page) => at(href, page)) && !OPEN.some((page) => at(href, page))
    );
}

/** `nav` without the pages that always end in a refusal for a user of `reach`. */
export function offered(nav: NavGroup[], reach: Reach): NavGroup[] {
    return nav.flatMap((group): NavGroup[] => {
        const items = group.items.flatMap((item): NavGroup['items'] => {
            if (!item.items) return item.href !== undefined && closed(item.href, reach) ? [] : [item];
            const pages = item.items.filter((page) => !closed(page.href, reach));
            return pages.length > 0 ? [{ ...item, items: pages }] : [];
        });
        return items.length > 0 ? [{ ...group, items }] : [];
    });
}

/** Whether a tab of a record is offered to a user of `reach`; the one they are on, `active`, stays. */
export function offeredTo(reach: Reach, active: string) {
    return (tab: Readonly<{ key: string; open?: (reach: Reach) => boolean }>) =>
        tab.key === active || (tab.open?.(reach) ?? true);
}
