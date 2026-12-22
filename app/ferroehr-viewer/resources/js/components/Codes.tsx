// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { KeyText } from '@ferrohealth/ui';
import { Fragment } from 'react';

/** `codes` joined by commas, each of which may wrap at its underscores and dots before inside a word. */
export function Codes({ codes }: Readonly<{ codes: readonly string[] }>) {
    return codes.map((code, index) => (
        <Fragment key={`${index} ${code}`}>
            {index > 0 ? ', ' : null}
            <KeyText text={code} />
        </Fragment>
    ));
}
