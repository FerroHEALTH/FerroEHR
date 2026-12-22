// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** The SMART discovery document; the overview's file answers the build. */
export const answers: Answer[] = [get('.well-known/smart-configuration', fixture('smart-configuration.json'))];
