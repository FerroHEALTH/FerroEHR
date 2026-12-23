// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { lastStep, type Progress } from './repository';

/** A stream of `pieces`, cut where the test cuts them. */
function stream(pieces: readonly string[]): ReadableStream<Uint8Array> {
    const encoder = new TextEncoder();
    return new ReadableStream({
        start(controller) {
            for (const piece of pieces) controller.enqueue(encoder.encode(piece));
            controller.close();
        },
    });
}

/** What `lastStep` answers for `pieces`, and the progress it told. */
async function read(pieces: readonly string[]) {
    const told: Progress[] = [];
    const last = await lastStep(stream(pieces), (progress) => told.push(progress));
    return { last, told };
}

describe('lastStep', () => {
    it('tells each running step and answers the last one, wherever the lines are cut', async () => {
        const { last, told } = await read([
            '{"state":"running","ehrs":1,"ehrsTotal":2,"par',
            'ties":0}\n{"state":"running","ehrs":2,"ehrsTotal":2,"parties":1}\n{"state":',
            '"read","value":[]}\n',
        ]);
        expect(told).toEqual([
            { ehrs: 1, ehrsTotal: 2, parties: 0 },
            { ehrs: 2, ehrsTotal: 2, parties: 1 },
        ]);
        expect(last).toEqual({ state: 'read', value: [] });
    });

    it('answers no success for a stream that ends before the last step', async () => {
        const { last } = await read(['{"state":"running","ehrs":1,"ehrsTotal":null,"parties":0}\n{"state":"re']);
        expect(last).toEqual({ state: 'failed', failure: { kind: 'unreachable', status: null } });
    });
});
