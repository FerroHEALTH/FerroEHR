// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { WriteMagnitude } from '@/lib/magnitude';
import { endOf, readRecorded } from '@/lib/recorded';
import { whoText, type EntryWords } from '@/lib/rm';
import { useRecorded } from '@/lib/use-recorded';
import type { About, Order, Problem, ProblemStanding } from '@/types/view';

/** The onset of a problem after "Since", written as a partial date. */
export function useOnset(): (value: string) => string {
    const t = useViewerMessages().summary;
    const { day } = useRecorded();
    return (value) => (readRecorded(value) ? fill(t.since, { date: day(value) }) : day(value));
}

/** `about` in words: "About foetus, not the patient" (RM 1.2.0 `ENTRY.subject`). */
export function aboutText(about: About, words: Pick<EntryWords, 'about' | 'another'>): string {
    return fill(words.about, { who: whoText(about.relationship, about.name) || words.another });
}

/**
 * The lists a problem stands in: `open` when no end is recorded or it came back or is in remission, `history` when the record says that it
 * is past or inactive, and `ended`. A problem is called active only where the record
 * says so; the archetype gives a missing date of resolution no meaning.
 */
export type ProblemList = 'open' | 'history' | 'ended';

/**
 * When a problem ended or went into remission (`problem_diagnosis` `at0030` holds either), in words: the bare
 * date beside a standing that says which, and with its meaning beside any other; `null` without a date.
 */
export function useEnded(): (problem: Problem) => string | null {
    const t = useViewerMessages().problems;
    const { day } = useRecorded();
    return ({ resolved, standing }) => {
        if (resolved === null) return null;
        const date = day(resolved);
        return standing === 'resolved' || standing === 'remission' ? date : fill(t.ended, { date });
    };
}

/** The list each standing belongs to. */
const LISTED: Readonly<Record<ProblemStanding, ProblemList>> = {
    active: 'open',
    relapsed: 'open',
    remission: 'open',
    open: 'open',
    past: 'history',
    inactive: 'history',
    resolved: 'ended',
    refuted: 'ended',
};

/** The problems of the patient among `problems` that stand in `list`. */
export function problemsIn(problems: Problem[], list: ProblemList): Problem[] {
    return problems.filter((problem) => problem.about === null && LISTED[problem.standing] === list);
}

/**
 * Where an order stands: `unknown` when the record does not say which of its orders a step ended, or
 * when its stop or its expiry cannot be read. A partial one has passed when its last part has.
 */
export type OrderStatus =
    | 'active'
    | 'stopped'
    | 'expired'
    | 'cancelled'
    | 'aborted'
    | 'completed'
    | 'postponed'
    | 'suspended'
    | 'unknown';

/** The instruction states that end or halt an order (RM 1.2.0 `ehr`, The Standard Instruction State Machine). */
const HALTED: Readonly<Record<string, OrderStatus>> = {
    '527': 'postponed',
    '528': 'cancelled',
    '530': 'suspended',
    '531': 'aborted',
    '532': 'completed',
    '533': 'expired',
};

/**
 * Where `order` stands at `now`: what its latest step says, else its stop and its expiry
 * (`INSTRUCTION.expiry_time`), else active.
 */
export function orderStatus(order: Order, now: string): OrderStatus {
    if (order.state !== null) {
        if (order.state.code === null) return 'unknown';
        const halted = HALTED[order.state.code];
        if (halted) return halted;
    }
    const past = (text: string | null) => {
        const at = text === null ? null : readRecorded(text);
        return at !== null && endOf(at) <= Date.parse(now);
    };
    if (past(order.stop)) return 'stopped';
    if (past(order.expiry)) return 'expired';
    const unread = [order.stop, order.expiry].some((text) => text !== null && readRecorded(text) === null);
    return unread ? 'unknown' : 'active';
}

/** Whether an order is an active one of the patient at `now`. */
export function isActiveOrder(order: Order, now: string): boolean {
    return order.about === null && orderStatus(order, now) === 'active';
}

/** Whether an order of the patient may still count at `now`: active, halted for a while, or not known to have ended. */
export function isOpenOrder(order: Order, now: string): boolean {
    return order.about === null && ['active', 'postponed', 'suspended', 'unknown'].includes(orderStatus(order, now));
}

/** Which side of its normal range a value lies on, or `null` when it is normal or not said. */
export type Flag = 'high' | 'low' | null;

/**
 * The flag of a value from the normal status it carries (the openEHR normal statuses `HHH`, `HH`,
 * `H`, `N`, `L`, `LL` and `LLL`, RM 1.2.0 `DV_ORDERED.normal_status`), or, when it carries none, from
 * the normal range it carries (`DV_ORDERED.normal_range`). A bound (`DV_QUANTIFIED.magnitude_status`)
 * flags a value only when all it can be lies outside the range.
 */
export function flagOf(
    reading: Readonly<{
        value: string | null;
        status: string | null;
        bound?: string | null;
        low?: string | null;
        high?: string | null;
        lowExcluded?: boolean;
        highExcluded?: boolean;
    }>,
): Flag {
    if (reading.status !== null) {
        if (/^H{1,3}$/.test(reading.status)) return 'high';
        if (/^L{1,3}$/.test(reading.status)) return 'low';
        return null;
    }
    const value = Number(reading.value);
    if (reading.value === null || !Number.isFinite(value)) return null;
    const bound = reading.bound ?? '=';
    const high = reading.high != null ? Number(reading.high) : Infinity;
    const low = reading.low != null ? Number(reading.low) : -Infinity;
    if (
        !bound.startsWith('<') &&
        (value > high || (value === high && (bound === '>' || reading.highExcluded === true)))
    )
        return 'high';
    if (!bound.startsWith('>') && (value < low || (value === low && (bound === '<' || reading.lowExcluded === true))))
        return 'low';
    return null;
}

/** A value as a query of the record reads it: its magnitude with its bound, or its text. */
export type Recorded = Readonly<{
    value: string | null;
    bound?: string | null;
    over?: string | null;
    text?: string | null;
    precision?: number | null;
    accuracy?: Readonly<{ half: string; percent: boolean }> | null;
}>;

/**
 * `recorded` as a page writes it, without its units: the bound before the magnitude ("< 5",
 * `DV_QUANTIFIED.magnitude_status`), a proportion as a fraction, or the text of a value that is no
 * number. `write` writes a magnitude in the page's language with the decimals it was stated in.
 */
export function writtenValue(recorded: Recorded, write: WriteMagnitude): string {
    const magnitude = (text: string) =>
        Number.isFinite(Number(text)) ? write(Number(text), recorded.precision ?? null) : text;
    if (recorded.value === null) return recorded.text ?? '';
    return [
        recorded.bound && recorded.bound !== '=' ? `${recorded.bound} ` : '',
        magnitude(recorded.value),
        recorded.over ? `/${magnitude(recorded.over)}` : '',
    ].join('');
}

/** The accuracy `recorded` carries, after its units: " ± 0.5" or " ± 5 %" (`DV_AMOUNT.accuracy`), else nothing. */
export function writtenAccuracy(recorded: Recorded, write: WriteMagnitude): string {
    if (!recorded.accuracy) return '';
    return ` ± ${write(Number(recorded.accuracy.half), null)}${recorded.accuracy.percent ? ' %' : ''}`;
}

/**
 * Which side of the stated magnitude the real value lies, for the mark of a chart: `under` for "<" and
 * "<=", `over` for ">" and ">=", `about` for "~", and nothing for a measured one (RM 1.2.0
 * `DV_QUANTIFIED.magnitude_status`, absent means "=").
 */
export function boundSide(status: string | null): 'under' | 'over' | 'about' | undefined {
    if (status === '<' || status === '<=') return 'under';
    if (status === '>' || status === '>=') return 'over';
    return status === '~' ? 'about' : undefined;
}
