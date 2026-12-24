// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, post, remove, type Answer } from '../answer.ts';

const loggers = fixture('management-loggers.json');

/** The log filter, and the filter as a change and a reset leave it. */
export const answers: Answer[] = [
    get('/management/loggers', loggers),
    post('/management/loggers', loggers),
    remove('/management/loggers', loggers),
];
