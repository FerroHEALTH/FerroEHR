// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** What the repository page reads alone: the redacted configuration. */
export const answers: Answer[] = [get('/management/env', fixture('management-env.json'))];
