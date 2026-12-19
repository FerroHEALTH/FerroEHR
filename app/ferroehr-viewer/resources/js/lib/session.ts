// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { SignOut } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';

/**
 * Where Log out posts: the session's logout, with the CSRF token the root view wrote, read when
 * the menu draws since it changes at each sign-in. The answer may send the browser on to the
 * provider's end-session endpoint, so the library posts a real form.
 */
export function signOut(): SignOut {
    const token = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content ?? '';
    return { action: '/logout', fields: { _token: token } };
}

/** Whether the session still holds, as `GET /session` answers. */
export async function isSignedIn(): Promise<boolean> {
    const answer = await fetch('/session', { credentials: 'same-origin', cache: 'no-store' });
    return answer.ok;
}

/** Keeps the user's language in the session and redraws the page in it. */
export function changeLanguage(locale: string) {
    router.put('/language', { locale }, { preserveScroll: true });
}
