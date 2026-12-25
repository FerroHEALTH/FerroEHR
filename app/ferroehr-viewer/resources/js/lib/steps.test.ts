// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { lastStep } from './steps';

type Step = { state: string; done?: number };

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

/** What `lastStep` answers for `pieces`, and the steps it told before. */
async function read(pieces: readonly string[]) {
    const told: Step[] = [];
    const last = await lastStep<Step>(stream(pieces), (step) => {
        if (step.state !== 'running') return false;
        told.push(step);
        return true;
    });
    return { last, told };
}

describe('lastStep', () => {
    it('tells each step and answers the last one, wherever the lines are cut', async () => {
        const { last, told } = await read([
            '{"state":"running","do',
            'ne":1}\n{"state":"running","done":2}\n{"state":',
            '"read"}\n',
        ]);
        expect(told).toEqual([
            { state: 'running', done: 1 },
            { state: 'running', done: 2 },
        ]);
        expect(last).toEqual({ state: 'read' });
    });

    it('answers null for a stream that ends before the last step', async () => {
        const { last, told } = await read(['{"state":"running","done":1}\n{"state":"re']);
        expect(told).toHaveLength(1);
        expect(last).toBeNull();
    });
});
