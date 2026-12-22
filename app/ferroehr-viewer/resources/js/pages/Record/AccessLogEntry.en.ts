// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/AccessLogEntry.tsx` in English. */
export const accessLogEntry = {
    title: 'Access log entry',
    back: 'Access log',
    heading: '{action} by {who} on {date}',
    happened: 'What happened',
    accessor: 'Accessor',
    kind: 'Kind',
    role: 'Role',
    organisation: 'Organisation',
    ground: 'Ground',
    purpose: 'Purpose',
    action: 'Action',
    operation: 'Operation',
    refusal: 'Reason refused',
    client: 'Client',
    requestId: 'Request id',
    reachedTitle: 'What was reached',
    reachedCaption: 'The items this access reached',
    object: 'Object',
    template: 'Template',
    version: 'Version',
    delivered: 'Delivered',
    yes: 'Yes',
    no: 'Withheld',
    notApplicable: 'n/a',
    nothing: 'This access reached no item.',
    logged: 'The person sees this entry in their own access log. Opening it here is logged too.',
    tombstoneTitle: 'Entry removed',
    tombstoneLine:
        'The entry recorded {recorded} was removed {removed}, when its retention ended. The log keeps its place.',
    removalGrounds: 'Grounds',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    accessLogEntry: 'Entry',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessLogEntry: typeof accessLogEntry;
    }
    interface PageNav {
        accessLogEntry: string;
    }
}
