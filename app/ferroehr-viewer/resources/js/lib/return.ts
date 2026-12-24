// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The page a session ended on, for the same user to come back to after signing in again. It stands
// in this tab alone, from the end of the session to the next sign-in, and never in an address, which
// a proxy's log, the browser's history or the provider would keep. No specification governs it: our
// own design.

/** Where the tab keeps the page. */
const KEY = 'ferroehr_viewer_return';

/** How long after the end of a session its page is still returned to. */
const FOR = 15 * 60 * 1000;

/** The longest page kept, in characters. */
const LONGEST = 2048;

/** The pages around the sign-in, which are no page to return to. */
const AROUND = /^\/(?:auth|login|logout|session|session-expired|sign-in|signed-out)(?:[/?#]|$)/;

/** A page with the key of the user it was drawn for (`views::user::User::key`). */
type Seen = { page: string; user: string };

/** The page on screen, in memory alone: nothing is written while the session lives. */
let seen: Seen | null = null;

/** Notes the page on screen, or that it belongs to no user who could come back to it. */
export function see(page: string, user: string | null) {
    seen = user === null ? null : { page, user };
}

/** Keeps the page the session ended on in this tab. A tab without storage keeps nothing. */
export function keepPage() {
    if (!seen) return;
    try {
        sessionStorage.setItem(KEY, JSON.stringify({ ...seen, ended: Date.now() }));
    } catch {
        // The next sign-in then lands on the overview, as it does for anyone else.
    }
    seen = null;
}

/** Forgets the page, on screen and kept: a user who signs out does not come back to it. */
export function forgetPage() {
    seen = null;
    take();
}

/**
 * The page `user` comes back to, or null: for another user, an entry that is old or not one this
 * viewer wrote, and an address of another origin. The entry is gone after this, whatever it held.
 */
export function pageFor(user: string): string | null {
    const kept = take();
    if (kept === null) return null;
    let entry: unknown;
    try {
        entry = JSON.parse(kept);
    } catch {
        return null;
    }
    if (typeof entry !== 'object' || entry === null) return null;
    const { page, user: of, ended } = entry as Partial<Record<'page' | 'user' | 'ended', unknown>>;
    if (typeof page !== 'string' || typeof ended !== 'number' || of !== user) return null;
    const since = Date.now() - ended;
    return since >= 0 && since < FOR ? own(page) : null;
}

/** The entry of this tab, taken out of it. */
function take(): string | null {
    try {
        const kept = sessionStorage.getItem(KEY);
        sessionStorage.removeItem(KEY);
        return kept;
    } catch {
        return null;
    }
}

/** `page` when it is a page of this viewer: one leading slash, which no `//` or `\` turns into a host. */
function own(page: string): string | null {
    if (page.length > LONGEST || !/^\/(?!\/)[!-[\]-~]*$/.test(page) || AROUND.test(page)) return null;
    return new URL(page, location.origin).origin === location.origin ? page : null;
}
