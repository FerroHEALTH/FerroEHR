// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, post, type Answer } from '../answer.ts';

/** An ADL 1.4 template the CDR stores. */
export const answers: Answer[] = [
    post('openehr/v1/definition/template/adl1.4', fixture('template-uploaded.json', 201)),
];
