// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of the pages, one section each, which `<Page>.en.ts` declares for its own page. */
export interface PageMessages {}

/** The names the sidebar and the breadcrumbs give pages, which `<Page>.en.ts` declares for its own. */
export interface PageNav {}

/** What a page's file of one language exports: its section, and its `nav` and `notices` words. */
export type PageFile = Record<string, object>;

/** The words shared by every language's catalogue: the shell's, and the names and notices of no one page. */
type Shell = { nav: object; notices: object };

/**
 * `shell` with the words of every page file, by path. A page adds its section under its own name,
 * and its `nav` and `notices` words to the shell's.
 *
 * Throws when two files name one word, so a page never loses its words to another's.
 */
export function compose<S extends Shell>(shell: S, files: Record<string, PageFile>) {
    const words: Record<string, object> = { ...shell, nav: { ...shell.nav }, notices: { ...shell.notices } };
    for (const [path, file] of Object.entries(files)) {
        for (const [name, section] of Object.entries(file)) {
            if (name === 'nav' || name === 'notices') add(words[name] ?? {}, section, `${path}: ${name}`);
            else add(words, { [name]: section }, path);
        }
    }
    return words as Omit<S, 'nav'> & { nav: S['nav'] & PageNav } & PageMessages;
}

/** Adds each word of `more` to `words`, and throws when `words` has it already. */
function add(words: object, more: object, from: string) {
    for (const [name, word] of Object.entries(more)) {
        if (name in words) throw new Error(`${from}: "${name}" is already named`);
        Object.assign(words, { [name]: word });
    }
}
