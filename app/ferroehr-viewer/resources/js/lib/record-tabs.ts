// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Messages } from '@/lang/en';
import type { Reach } from '@/lib/reach';

/** One view of a record, drawn as a tab of its header. */
type RecordTab = Readonly<{
    /** Where the tab stands among the record's tabs, smallest first. */
    order: number;
    /** The path below the record's address; the summary has none. */
    view?: string;
    /** The tab's name, from its page's own words. */
    title: (messages: Messages) => string;
    /** Whom the CDR answers the view, where that rests on the role alone. */
    open?: (reach: Reach) => boolean;
}>;

/**
 * Every tab of a record, one line each in name order, so pages added side by side touch different
 * lines. `order` places a tab in the header.
 */
const registry = {
    access: { order: 84, view: 'access', title: (m) => m.access.tab },
    accessLog: { order: 90, view: 'access-log', title: (m) => m.accessLog.tab, open: (r) => r.accessLog },
    care: { order: 82, view: 'care', title: (m) => m.care.tab },
    compositions: { order: 20, view: 'compositions', title: (m) => m.compositions.tab },
    contributions: { order: 70, view: 'contributions', title: (m) => m.contributions.tab },
    legalMarks: { order: 85, view: 'legal-marks', title: (m) => m.legalMarks.tab, open: (r) => r.administrator },
    directory: { order: 55, view: 'directory', title: (m) => m.directory.tab },
    medication: { order: 40, view: 'medication', title: (m) => m.medication.tab },
    problems: { order: 30, view: 'problems', title: (m) => m.problems.tab },
    results: { order: 50, view: 'results', title: (m) => m.results.tab },
    status: { order: 60, view: 'status', title: (m) => m.ehrStatus.tab },
    summary: { order: 10, title: (m) => m.summary.tab },
    tags: { order: 80, view: 'tags', title: (m) => m.tags.tab },
} satisfies Record<string, RecordTab>;

/** The views of a record that are built, each its own page. */
export type RecordView = keyof typeof registry;

/** A record's tabs in the order the header draws them. */
export const recordTabs: readonly (RecordTab & { key: RecordView })[] = (Object.keys(registry) as RecordView[])
    .map((key) => ({ key, ...registry[key] }))
    .sort((a, b) => a.order - b.order);

/** The tabs a user of `reach` is offered; the one they are on stays. */
export function tabsFor(reach: Reach, active: RecordView) {
    return recordTabs.filter((tab) => tab.key === active || (tab.open?.(reach) ?? true));
}
