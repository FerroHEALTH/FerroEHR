// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The screens that need a signed-in user, each a Playwright project with a session of its own. */
export const SCREENS = ['desktop', 'desktop-dark', 'phone'] as const;

/** Where the sign-in setup keeps the cookies of the user signed in for `screen`. */
export const userOf = (screen: (typeof SCREENS)[number]) => `test-results/.auth/${screen}.json`;
