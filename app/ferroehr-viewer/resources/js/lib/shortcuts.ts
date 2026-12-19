// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { GoTo, Shortcut } from '@ferrohealth/ui';

import type { Messages } from '@/lang/en';

/** The pages `G` then a letter opens, which the shell answers and its dialog lists under "Go to". */
export function goToKeys(t: Messages['shortcuts']): GoTo[] {
    return [
        { key: 'd', href: '/', label: t.dashboard },
        { key: 'h', href: '/help', label: t.help },
    ];
}

/** The shortcuts that hold on every page, beside the shell's go-to keys. */
export function generalShortcuts(t: Messages['shortcuts']): Shortcut[] {
    return [
        { label: t.search, keys: ['⌘', 'K'] },
        { label: t.list, keys: ['?'] },
        { label: t.sidebar, keys: ['⌘', 'B'] },
        { label: t.close, keys: ['Esc'] },
    ];
}

/** Every shortcut in one list, as Help and Preferences show them. */
export function everyShortcut(t: Messages['shortcuts']): Shortcut[] {
    return [
        ...generalShortcuts(t),
        ...goToKeys(t).map(({ key, label }) => ({ label, keys: ['G', key.toUpperCase()] })),
    ];
}
