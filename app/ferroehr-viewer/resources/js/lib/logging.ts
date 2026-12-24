// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** One directive of a log filter: a module, or none for every module, and its level. */
export type Directive = { module: string | null; level: string };

/**
 * The directives of a `tracing` filter such as `info,ferroehr::aql=debug`: a bare level sets every
 * module, `module=level` one module. A directive with a span or field filter is kept whole as its module.
 */
export function directives(filter: string): Directive[] {
    return filter
        .split(',')
        .map((part) => part.trim())
        .filter((part) => part !== '')
        .map((part) => {
            const at = part.lastIndexOf('=');
            return at < 0 ? { module: null, level: part } : { module: part.slice(0, at), level: part.slice(at + 1) };
        });
}
