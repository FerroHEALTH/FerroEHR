// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The views of a template's page, and the files it serves. */
export type TemplateView = 'tree' | 'web' | 'source' | 'compositions' | 'download' | 'example';

/** The address of a template's page, or of one of its views. */
export function templateHref(id: string, view: TemplateView = 'tree'): string {
    const page = `/templates/${encodeURIComponent(id)}`;
    return view === 'tree' ? page : `${page}/${view}`;
}

/** The address of the query builder on the template `id`. */
export function buildHref(id: string): string {
    return `/queries/build?template=${encodeURIComponent(id)}`;
}
