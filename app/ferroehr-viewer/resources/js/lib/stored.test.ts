// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { lineDiff, storedHref, written } from './stored';

describe('lineDiff', () => {
    it('keeps the common lines and marks what the newer text removes and adds', () => {
        expect(lineDiff('SELECT c\nORDER BY t', 'SELECT c\nORDER BY t DESC\nLIMIT $limit')).toEqual([
            { kind: 'same', text: 'SELECT c' },
            { kind: 'removed', text: 'ORDER BY t' },
            { kind: 'added', text: 'ORDER BY t DESC' },
            { kind: 'added', text: 'LIMIT $limit' },
        ]);
    });

    it('marks every line of two equal texts as the same', () => {
        expect(lineDiff('a\nb', 'a\nb').every((line) => line.kind === 'same')).toBe(true);
    });
});

describe('a stored query', () => {
    it('is addressed by its qualified name', () => {
        expect(storedHref('org.example::q', 'versions')).toBe('/queries/stored/org.example::q/versions');
    });

    it('writes its parameters with their dollar sign', () => {
        expect(written(['ehr_id', 'since'])).toBe('$ehr_id, $since');
    });
});
