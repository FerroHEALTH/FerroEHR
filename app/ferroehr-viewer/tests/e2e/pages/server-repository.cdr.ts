// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** What the repository page reads: the redacted configuration and two admin reports. */
export const answers: Answer[] = [
    get('extensions/v1/admin/config', fixture('admin-config.json')),
    get('extensions/v1/admin/report/contribution/count', fixture('report-contributions.json')),
    get('extensions/v1/admin/report/composition_version/count', fixture('report-composition-versions.json')),
];
