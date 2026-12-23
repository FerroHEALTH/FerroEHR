// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vite-plus/test';

import { posted, useConsequences, type DirectiveRow } from '@/lib/directive';
import type { AccessDirective } from '@/types/view';

const documents = [{ voId: 'd1', name: 'Admission note', start: null }];
const kinds = [
    { id: 'notes.v1', name: 'Mental health note', held: 3 },
    { id: 'lab.v1', name: 'Laboratory report', held: 0 },
];
const data = {
    categories: [
        { id: 'urn:a|Laboratory-Reports', code: 'Laboratory-Reports', name: null, mapped: true, held: 3 },
        { id: 'urn:a|Medical-Imaging', code: 'Medical-Imaging', name: null, mapped: false, held: 0 },
    ],
    sensitivities: [{ id: 'urn:b|V', code: 'V', name: 'Mental health', mapped: true, held: 1 }],
};
const gp = { uid: 'p1', kind: 'PERSON', name: 'GP Lou Sample' };

function Said({ stored, rows }: Readonly<{ stored: AccessDirective[]; rows: DirectiveRow[] }>) {
    const { changes, hides } = useConsequences(documents, kinds, data)(stored, rows);
    return (
        <p>
            {changes.map((one) => `${one.name}: ${one.lines.join(' ')}`).join(' ')} hides={String(hides)}
        </p>
    );
}

/** What the summary says of `rows` over the directives `stored`. */
function said(rows: DirectiveRow[], stored: AccessDirective[] = []): string {
    return renderToStaticMarkup(<Said stored={stored} rows={rows} />).replaceAll(/<[^>]*>/g, '');
}

const hidden: DirectiveRow = {
    name: 'Hidden',
    kind: 'restriction',
    effect: 'deny',
    covers: 'kinds',
    kinds: ['notes.v1'],
    names: [],
    except: [gp],
    emergency: true,
};

describe('the summary before the settings are committed', () => {
    it('says who no longer sees what, who still does and what an emergency opens', () => {
        const text = said([hidden]);
        expect(text).toContain(
            'Every health professional: no longer sees every document of these kinds: Mental health note (3 now).',
        );
        expect(text).toContain('This does not apply to GP Lou Sample.');
        expect(text).toContain('In an emergency,');
        expect(text).toContain('hides=true');
    });

    it('warns that a kind the record holds none of hides nothing yet', () => {
        expect(said([{ ...hidden, kinds: ['lab.v1'] }])).toContain(
            'There is none that this covers now. It covers what is added later.',
        );
        expect(said([hidden])).not.toContain('none that this covers');
    });

    it('names a category in words and a sensitivity as the access policy does, each with its count', () => {
        expect(
            said([{ ...hidden, covers: 'categories', kinds: [], categories: ['urn:a|Laboratory-Reports'] }]),
        ).toContain('no longer sees every document of these categories: Laboratory and other test results (3 now).');
        expect(said([{ ...hidden, covers: 'sensitivities', kinds: [], sensitivities: ['urn:b|V'] }])).toContain(
            'every document the access policy marks as: Mental health (1 now)',
        );
    });

    it('never says that the person has no such documents', () => {
        const text = said([{ ...hidden, covers: 'categories', kinds: [], categories: ['urn:a|Medical-Imaging'] }]);
        expect(text).toContain('There is none that this covers now.');
        expect(text).not.toMatch(/record holds none|no such|has no/);
    });

    it('never calls a refusal hidden', () => {
        const text = said([{ ...hidden, kind: 'consent', emergency: false }]);
        expect(text).toContain('is refused');
        expect(text).toContain('is told so');
        expect(text).toContain('An emergency does not open it either.');
        expect(text).toContain('hides=false');
    });

    it('says that a permission lifts no refusal', () => {
        const text = said([
            { name: 'GP', kind: 'consent', effect: 'permit', covers: 'record', names: [gp], emergency: false },
        ]);
        expect(text).toContain('GP Lou Sample: may see the whole record');
        expect(text).toContain('This lifts no restriction or refusal.');
        expect(text).not.toContain('emergency');
    });

    it('names a stored directive that goes, and leaves out one that stays', () => {
        const stored: AccessDirective = {
            name: 'No research use',
            kind: 'opt_out',
            effect: 'deny',
            covers: [],
            names: [],
            except: [],
            operations: [],
            purposes: [],
            from: null,
            until: null,
            emergency: false,
        };
        expect(said([], [stored])).toContain('No research use: This directive no longer applies.');
        expect(said([{ kept: 0, name: 'No research use', emergency: false }], [stored])).not.toContain(
            'No research use',
        );
        expect(said([{ kept: 0, name: 'No research use', emergency: true }], [stored])).toContain('In an emergency,');
    });
});

describe('a new directive as the server reads it', () => {
    it('leaves out the names of parties and empty days', () => {
        const sent = posted({ ...hidden, from: '', until: '2027-01-31' });
        expect(sent.except).toEqual([{ uid: 'p1', kind: 'PERSON' }]);
        expect(sent.from).toBeUndefined();
        expect(sent.until).toBe('2027-01-31');
    });
});
