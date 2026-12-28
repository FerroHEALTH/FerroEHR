// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Fragment } from 'react';

/** A template id or an archetype id, which may break after a dot, a hyphen or an underscore. */
export function DefinitionId({ id }: Readonly<{ id: string }>) {
    return id.split(/(?<=[._-])/).map((part, index) => (
        <Fragment key={index}>
            {index > 0 ? <wbr /> : null}
            {part}
        </Fragment>
    ));
}
