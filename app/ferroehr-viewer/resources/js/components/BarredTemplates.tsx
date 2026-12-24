// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { FieldDescription } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useReach } from '@/lib/reach';

/**
 * Which of the templates `of` a form leaves out, because the access policy keeps the user from writing
 * them on every record. It rests on the policy alone, so it says nothing of the record on the page.
 */
export function BarredTemplates({ of }: Readonly<{ of: string[] }>) {
    const t = useViewerMessages().reach;
    const { barredTemplates } = useReach();
    const barred = of.filter((template) => barredTemplates.includes(template));
    if (barred.length === 0) return null;
    return <FieldDescription>{fill(t.barred, { templates: barred.join(', ') })}</FieldDescription>;
}
