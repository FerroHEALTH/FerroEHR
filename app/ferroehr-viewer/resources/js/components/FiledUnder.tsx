// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Sections } from '@/types/view';

/** The headings an entry was filed under, in words, or `null` for one that stands under none. */
export function useFiledUnder(): (sections: Sections) => string | null {
    const t = useViewerMessages().record;
    return (sections) => {
        if (sections === null) return t.sectionUnread;
        return sections.length === 0 ? null : fill(t.section, { section: sections.join(' › ') });
    };
}

/** The headings an entry was filed under, as its author wrote them: a heading can say what no code does. */
export function FiledUnder({ sections }: Readonly<{ sections: Sections }>) {
    const text = useFiledUnder()(sections);
    return text === null ? null : <span className="text-muted-foreground text-xs break-words">{text}</span>;
}
