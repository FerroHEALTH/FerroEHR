// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { NavGroup } from '@ferrohealth/ui';
import { describe, expect, test } from 'vite-plus/test';

import { closed, offered, offeredTo, type Reach } from '@/lib/reach';
import { recordTabs, type RecordView } from '@/lib/record-tabs';

const administrator: Reach = {
    records: true,
    administrator: true,
    accessLog: true,
    parties: true,
    definitions: true,
    barredTemplates: [],
};
const clinician: Reach = { ...administrator, administrator: false, accessLog: false };

const nav: NavGroup[] = [
    { label: 'Records', items: [{ title: 'Patients', href: '/patients' }] },
    {
        label: 'Console',
        items: [
            {
                title: 'Server',
                items: [
                    { title: 'Overview', href: '/server' },
                    { title: 'Integrity', href: '/server/integrity' },
                ],
            },
            {
                title: 'Access policy',
                items: [
                    { title: 'Policy', href: '/access-policy' },
                    { title: 'Grants', href: '/access-policy/grants' },
                    { title: 'Registers', href: '/access-policy/registers' },
                ],
            },
        ],
    },
    { label: 'Audit', items: [{ title: 'Audit trail', href: '/audit' }] },
];

const hrefs = (groups: NavGroup[]) =>
    groups.flatMap((group) => group.items.flatMap((item) => item.items?.map((page) => page.href) ?? [item.href]));

describe('the pages a user is offered', () => {
    test('the configuration of the CDR is an administratorâs to read', () => {
        expect(closed('/settings', administrator)).toBe(false);
        expect(closed('/settings', clinician)).toBe(true);
        expect(closed('/server/logging', clinician)).toBe(false);
    });

    test('an administrator is offered every page', () => {
        expect(offered(nav, administrator)).toEqual(nav);
    });

    test('anybody else is offered none that always refuses them, and no empty group', () => {
        const left = offered(nav, clinician);
        expect(hrefs(left)).toEqual(['/patients', '/server', '/access-policy/grants']);
        expect(left.map((group) => group.label)).toEqual(['Records', 'Console']);
    });
});

describe('the tabs of a record', () => {
    const keys = (reach: Reach, active: RecordView) =>
        recordTabs.filter(offeredTo(reach, active)).map((tab) => tab.key);

    test('leave out what the role never reads', () => {
        expect(keys(administrator, 'summary')).toEqual(expect.arrayContaining(['legalMarks', 'accessLog']));
        const left = keys(clinician, 'summary');
        expect(left).not.toContain('legalMarks');
        expect(left).not.toContain('accessLog');
        expect(left).toEqual(expect.arrayContaining(['access', 'care', 'status']));
    });

    test('keep the page the user is on', () => {
        expect(keys(clinician, 'legalMarks')).toContain('legalMarks');
    });

    test('give the record’s person their access log', () => {
        expect(keys({ ...clinician, accessLog: true }, 'summary')).toContain('accessLog');
    });
});
