// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { FolderRow } from '@/types/view';

/**
 * One folder of the editor, in document order below the root (`views::directory::EditedFolder`): `id`
 * names the row in the browser alone, `key` its position in the opened version, null for a new one.
 */
export type EditRow = { id: string; key: string | null; name: string; depth: number };

/** The editor's rows of a directory's folders, the root left out. */
export function editRows(folders: readonly FolderRow[]): EditRow[] {
    return folders
        .filter((folder) => folder.depth > 0)
        .map((folder) => ({ id: folder.key, key: folder.key, name: folder.name, depth: folder.depth }));
}

/** The index after the last folder below the row at `index`. */
function endOf(rows: readonly EditRow[], index: number): number {
    const depth = rows[index]?.depth ?? 0;
    let end = index + 1;
    while (end < rows.length && (rows[end]?.depth ?? 0) > depth) end += 1;
    return end;
}

/** The index of the sibling before the row at `index`, or -1. */
function siblingBefore(rows: readonly EditRow[], index: number): number {
    const depth = rows[index]?.depth ?? 0;
    for (let at = index - 1; at >= 0; at -= 1) {
        const found = rows[at]?.depth ?? 0;
        if (found === depth) return at;
        if (found < depth) return -1;
    }
    return -1;
}

/** `rows` with the folder at `index` and all below it put before the row `to`, at `depth`. */
function put(rows: readonly EditRow[], index: number, to: number, depth: number): EditRow[] {
    const end = endOf(rows, index);
    const shift = depth - (rows[index]?.depth ?? 0);
    const moved = rows.slice(index, end).map((row) => ({ ...row, depth: row.depth + shift }));
    return to <= index
        ? [...rows.slice(0, to), ...moved, ...rows.slice(to, index), ...rows.slice(end)]
        : [...rows.slice(0, index), ...rows.slice(end, to), ...moved, ...rows.slice(to)];
}

/** `rows` with a new folder: the last one inside the row at `parent`, or the last top folder. */
export function added(rows: readonly EditRow[], id: string, parent?: number): EditRow[] {
    const at = parent === undefined ? rows.length : endOf(rows, parent);
    const depth = parent === undefined ? 1 : (rows[parent]?.depth ?? 0) + 1;
    return [...rows.slice(0, at), { id, key: null, name: '', depth }, ...rows.slice(at)];
}

/** `rows` without the folder at `index` and all below it. */
export function removed(rows: readonly EditRow[], index: number): EditRow[] {
    return [...rows.slice(0, index), ...rows.slice(endOf(rows, index))];
}

/** A step a folder takes from its menu. */
export type Step = 'up' | 'down' | 'in' | 'out';

/** `rows` after the folder at `index` takes `step`, or null where it cannot. */
export function stepped(rows: readonly EditRow[], index: number, step: Step): EditRow[] | null {
    const depth = rows[index]?.depth ?? 0;
    const before = siblingBefore(rows, index);
    const end = endOf(rows, index);
    switch (step) {
        case 'up':
            return before < 0 ? null : put(rows, index, before, depth);
        case 'down':
            return rows[end]?.depth === depth ? put(rows, index, endOf(rows, end), depth) : null;
        case 'in':
            return before < 0 ? null : put(rows, index, index, depth + 1);
        case 'out': {
            if (depth <= 1) return null;
            let after = end;
            while (after < rows.length && (rows[after]?.depth ?? 0) >= depth) after += 1;
            return put(rows, index, after, depth - 1);
        }
    }
}

/** `rows` after the folder at `from` is dropped on the one at `to`: it goes before it, beside it. */
export function dropped(rows: readonly EditRow[], from: number, to: number): EditRow[] {
    if (to >= from && to < endOf(rows, from)) return [...rows];
    return put(rows, from, to, rows[to]?.depth ?? 1);
}

/** The key of the folder a slash-separated path of names leads to from the root (ITS-REST `path`), or null. */
export function keyAt(folders: readonly FolderRow[], path: string): string | null {
    let key = '';
    for (const name of path.split('/').filter((part) => part !== '')) {
        const depth = key === '' ? 1 : key.split('.').length + 1;
        const next = folders.find(
            (folder) =>
                folder.depth === depth && folder.name === name && (key === '' || folder.key.startsWith(`${key}.`)),
        );
        if (!next) return null;
        key = next.key;
    }
    return key;
}

/** The path of names from the root to the folder at `key`. */
export function pathOf(folders: readonly FolderRow[], key: string): string {
    if (key === '') return '/';
    const parts = key.split('.');
    return parts
        .map((_, index) => folders.find((folder) => folder.key === parts.slice(0, index + 1).join('.'))?.name ?? '')
        .map((name) => `/${name}`)
        .join('');
}
