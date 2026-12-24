// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { directives } from './logging';

describe('directives', () => {
    it('reads a bare level as every module and module=level as one', () => {
        expect(directives('info, ferroehr::aql=debug')).toEqual([
            { module: null, level: 'info' },
            { module: 'ferroehr::aql', level: 'debug' },
        ]);
    });

    it('reads an empty filter as no directive', () => {
        expect(directives(' , ')).toEqual([]);
    });
});
