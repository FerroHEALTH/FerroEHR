// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/**
 * The header that names the page a visit leaves, so a refused form goes back to it. The browser
 * sends no `Referer`, and the session is shared by every tab.
 */
export function leaving(
    headers: Record<string, string> | undefined,
    page: Readonly<{ pathname: string; search: string }>,
): Record<string, string> {
    return { ...headers, 'X-Viewer-Page': `${page.pathname}${page.search}` };
}
