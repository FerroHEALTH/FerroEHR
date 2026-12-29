// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vite-plus/test';

import { MarkedComposition, MarkFacts, type MarkCovers } from '@/components/MarkedComposition';

vi.mock('@/lib/use-recorded', () => ({ useRecorded: () => ({ day: (value: string) => value.slice(0, 10) }) }));

const EHR = '7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821';
const UNNAMED = 'No name, since this record is archived';

/** A composition the record's lists leave out. */
const unlisted = (voId: string): MarkCovers => ({ kind: 'object', voId, name: null, uid: null, start: null });

const row = (covers: MarkCovers) =>
    renderToStaticMarkup(<MarkedComposition ehrId={EHR} covers={covers} unnamed={UNNAMED} />);

describe('what a legal mark covers', () => {
    it('tells two compositions without a name apart and opens each', () => {
        const one = row(unlisted('4d5e6f7a-3b4c-4d5e-9f0a-1b2c3d4e5f6a'));
        const other = row(unlisted('6f7a8b9c-5d6e-4f7a-8b2c-3d4e5f6a7b8c'));
        expect(one).not.toBe(other);
        expect(one).toContain(`/patients/${EHR}/compositions/4d5e6f7a-3b4c-4d5e-9f0a-1b2c3d4e5f6a/latest`);
    });

    it('tells two compositions of one name apart by their day and id', () => {
        const markup = row({
            kind: 'object',
            voId: '2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e',
            name: 'Laboratory results',
            uid: '2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e::example.cdr::2',
            start: '2026-12-18T09:50:00Z',
        });
        expect(markup).toContain('2026-12-18');
        expect(markup).toContain('2b3c4d5e…');
    });

    it('names the whole id in the question, and offers to open what has no name', () => {
        const question = renderToStaticMarkup(
            <MarkFacts
                ehrId={EHR}
                covers={unlisted('2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e')}
                unnamed={UNNAMED}
                facts={[{ id: 'basis', label: 'Basis', value: 'Result to be discussed in person' }]}
            />,
        );
        expect(question).toContain('2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e');
        expect(question).toContain('Result to be discussed in person');
        expect(question).toContain('Open the composition');
    });
});
