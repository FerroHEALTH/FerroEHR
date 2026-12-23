// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** The purposes of use the CDR accepts, which a refused record and the preferences offer. */
export const answers: Answer[] = [get('extensions/v1/access/purposes', fixture('access-purposes.json'))];
