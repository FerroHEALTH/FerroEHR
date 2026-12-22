// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { added, dropped, editRows, keyAt, pathOf, removed, stepped, type EditRow } from './directory';

/** The invented folders: Episodes with two inside, then Letters. */
const folders = [
    { key: '', name: 'root', depth: 0, references: [] },
    { key: '0', name: 'Episodes', depth: 1, references: [] },
    { key: '0.0', name: 'Admission', depth: 2, references: [] },
    { key: '0.1', name: 'Outpatient', depth: 2, references: [] },
    { key: '1', name: 'Letters', depth: 1, references: [] },
];
const rows = editRows(folders);

/** The rows as `depth name`, in order. */
const drawn = (list: readonly EditRow[] | null) => list?.map((row) => `${row.depth} ${row.name}`);

describe('the folder editor', () => {
    it('adds a folder inside another, after those already there', () => {
        expect(drawn(added(rows, 'new-1', 0))).toEqual([
            '1 Episodes',
            '2 Admission',
            '2 Outpatient',
            '2 ',
            '1 Letters',
        ]);
        expect(drawn(added(rows, 'new-1'))?.at(-1)).toBe('1 ');
    });

    it('removes a folder with everything below it', () => {
        expect(drawn(removed(rows, 0))).toEqual(['1 Letters']);
    });

    it('moves a folder with everything below it past its siblings', () => {
        const moved = ['1 Letters', '1 Episodes', '2 Admission', '2 Outpatient'];
        expect(drawn(stepped(rows, 0, 'down'))).toEqual(moved);
        expect(drawn(stepped(rows, 3, 'up'))).toEqual(moved);
    });

    it('moves a folder into the one above it and out of its own', () => {
        expect(drawn(stepped(rows, 3, 'in'))).toEqual(['1 Episodes', '2 Admission', '2 Outpatient', '2 Letters']);
        expect(drawn(stepped(rows, 1, 'out'))).toEqual(['1 Episodes', '2 Outpatient', '1 Admission', '1 Letters']);
    });

    it('offers no step a folder cannot take', () => {
        expect(stepped(rows, 0, 'up')).toBeNull();
        expect(stepped(rows, 0, 'in')).toBeNull();
        expect(stepped(rows, 0, 'out')).toBeNull();
        expect(stepped(rows, 3, 'down')).toBeNull();
    });

    it('drops a folder before the one it lands on, at its depth, and never into itself', () => {
        expect(drawn(dropped(rows, 3, 2))).toEqual(['1 Episodes', '2 Admission', '2 Letters', '2 Outpatient']);
        expect(drawn(dropped(rows, 0, 2))).toEqual(drawn(rows));
    });
});

describe('a folder path', () => {
    it('names a folder from the root and back', () => {
        expect(keyAt(folders, '/Episodes/Outpatient')).toBe('0.1');
        expect(keyAt(folders, '/')).toBe('');
        expect(keyAt(folders, '/Outpatient')).toBeNull();
        expect(pathOf(folders, '0.1')).toBe('/Episodes/Outpatient');
    });
});
