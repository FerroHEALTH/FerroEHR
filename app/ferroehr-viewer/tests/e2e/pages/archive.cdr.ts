// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, post, type Answer } from '../answer.ts';

/** The moves of an EHR to and from the archival tier. */
export const answers: Answer[] = [post(/extensions\/v1\/admin\/archive\/ehrs(?:\/restore)?/, done)];
