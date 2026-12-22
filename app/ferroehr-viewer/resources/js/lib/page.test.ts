// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { leaving } from './page';

test('a visit names the page it leaves and keeps its own headers', () => {
    expect(leaving({ 'X-Other': 'kept' }, { pathname: '/patients', search: '?page=2' })).toEqual({
        'X-Other': 'kept',
        'X-Viewer-Page': '/patients?page=2',
    });
});
