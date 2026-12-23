// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, post, type Answer } from '../answer.ts';

/** The sweep over the stored versions. */
export const answers: Answer[] = [post('extensions/v1/admin/integrity/verify', fixture('integrity-verify.json'))];
