// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The views of a template's page, each a page of its own. */
export type TemplateView = 'tree' | 'web' | 'source' | 'download';

/** The address of a template's page, or of one of its views. */
export function templateHref(id: string, view: TemplateView = 'tree'): string {
    const page = `/templates/${encodeURIComponent(id)}`;
    return view === 'tree' ? page : `${page}/${view}`;
}
