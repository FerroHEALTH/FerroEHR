// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Error.tsx` in English. */
export const error = {
    forbidden: 'You do not have access to this page',
    forbiddenLine: 'The CDR does not grant your account this page. Ask an administrator for access.',
    roleLine: 'This page needs a role your account does not hold. Ask an administrator for it.',
    roleNeeded: 'Role needed',
    yourRoles: 'Your roles',
    noRole: 'None',
    help: 'Get help',
    notFound: 'This page does not exist',
    notFoundLine: 'The address may be wrong, or the page has moved.',
    unavailable: 'The CDR is not available',
    unavailableLine: 'The viewer could not reach the CDR. Try again in a moment.',
    back: 'Back to the overview',
};

declare module '@/lang/compose' {
    interface PageMessages {
        error: typeof error;
    }
}
