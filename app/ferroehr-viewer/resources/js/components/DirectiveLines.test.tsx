// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vite-plus/test';

import { DirectiveLines } from '@/components/DirectiveLines';
import { once, openDirective } from '@/lib/access';
import type { AccessDirective } from '@/types/view';

// The lines write a recorded time in the user's zone and format, which the page they stand on holds.
vi.mock('@inertiajs/react', async (actual) => ({
    ...(await actual<typeof import('@inertiajs/react')>()),
    usePage: () => ({ props: { preferences: { timeZone: null, dateFormat: 'medium' }, site: { time_zone: 'UTC' } } }),
}));

/** The words the lines of a deny with `set` draw, their markup left out. */
function words(set: Partial<AccessDirective>): string {
    const markup = renderToStaticMarkup(<DirectiveLines directive={{ ...openDirective, effect: 'deny', ...set }} />);
    return markup
        .replaceAll(/<wbr\/?>/g, '')
        .replaceAll(/<\/span><span>/g, ' | ')
        .replaceAll(/<[^>]*>/g, '');
}

describe('the lines of an access directive', () => {
    it('say of a directive that limits nothing that it covers everything', () => {
        expect(words({})).toBe(
            'Names: Everyone it binds | Operations: Every operation | Covers: Whole record | ' +
                'Purposes: Every purpose | Period: Always',
        );
    });

    it('join every attribute of a scope by and, and the values of one by or', () => {
        expect(
            words({
                names: [
                    [
                        { kind: 'role', values: ['nurse'] },
                        { kind: 'organisation_type', values: ['emergency department'] },
                    ],
                    [{ kind: 'care_roles', values: ['case manager', 'social worker'] }],
                ],
            }),
        ).toContain(
            'Names: role nurse and organisation type emergency department; care role case manager or social worker',
        );
    });

    it('call only a party a party', () => {
        expect(words({ names: [[{ kind: 'care_path', values: ['team'] }]] })).toContain('Names: care path team |');
        expect(words({ names: [[{ kind: 'party', values: ['PERSON'] }]] })).toContain('Names: a named party |');
    });

    it('name the one archetype a rule is limited to', () => {
        const id = 'openEHR-EHR-COMPOSITION.mental_health_note.v1';
        expect(words({ covers: [[{ kind: 'archetypes', values: [id] }]] })).toContain(`Covers: archetype ${id} |`);
    });

    it('write an exception with its effect and what it names', () => {
        const exception: AccessDirective = {
            ...openDirective,
            name: 'Except the GP',
            effect: 'permit',
            names: [[{ kind: 'role', values: ['general practitioner'] }]],
        };
        expect(words({ exceptions: [exception] })).toContain(
            'Except: Except the GP: Permit · role general practitioner · Whole record',
        );
    });

    it('say until when a period without a start runs', () => {
        expect(words({ until: '2027-05-01T00:00:00Z' })).toContain('Period: Until ');
    });

    it('name what the directive holds and no page draws', () => {
        expect(words({ undrawn: ['legal_grounds', 'evidence'] })).toContain('Not shown here: legal grounds, evidence');
    });
});

describe('repeated scopes', () => {
    it('are written once with their count', () => {
        expect(once(['a named party', 'role nurse', 'a named party'])).toEqual(['a named party (2)', 'role nurse']);
    });
});
