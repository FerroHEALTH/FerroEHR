// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The views of a template's page, and the files it serves. */
export type TemplateView = 'tree' | 'web' | 'source' | 'compositions' | 'download' | 'example';

/** The address of a template's page, or of one of its views. */
export function templateHref(id: string, view: TemplateView = 'tree'): string {
    const page = `/templates/${encodeURIComponent(id)}`;
    return view === 'tree' ? page : `${page}/${view}`;
}

/** What the browser reads from a template file before it is uploaded. */
export type TemplatePreview = { templateId: string | null; archetypes: string[] };

/** An archetype id up to its major version, the part both ADL releases spell alike. */
const ARCHETYPE = /openEHR-[A-Za-z]+-[A-Z_]+\.[A-Za-z0-9_-]+\.v\d+/g;

/**
 * The template id and the archetypes a template file names: an OPT's `template_id` and its
 * `archetype_id` values, or an ADL 2 template's id after its `operational_template` header and
 * every archetype id in its text. Nothing is uploaded or validated here; the CDR does that.
 */
export function previewTemplate(text: string, adl: '1.4' | '2'): TemplatePreview {
    if (adl === '1.4') {
        const templateId = /<template_id>\s*<value>([^<]+)<\/value>/.exec(text)?.[1]?.trim() ?? null;
        const archetypes = [...text.matchAll(/<archetype_id>\s*<value>([^<]+)<\/value>/g)].map((match) =>
            (match[1] ?? '').trim(),
        );
        return { templateId, archetypes: [...new Set(archetypes)] };
    }
    const templateId = /^\s*operational_template\b[^\n]*\n\s*(\S+)/m.exec(text)?.[1] ?? null;
    const archetypes = [...text.matchAll(ARCHETYPE)]
        .map((match) => match[0])
        .filter((id) => templateId === null || !templateId.startsWith(id));
    return { templateId, archetypes: [...new Set(archetypes)] };
}

/** Whether two archetype ids name one archetype up to its major version. */
export function sameArchetype(held: string, named: string): boolean {
    const major = (id: string) => /^(.*\.v\d+)/.exec(id)?.[1] ?? id;
    return major(held) === major(named);
}

/** The address of the query builder on the template `id`. */
export function buildHref(id: string): string {
    return `/queries/build?template=${encodeURIComponent(id)}`;
}
