// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { changeCode, changeErrors, postedChange, replacedVersion, type StagedChange } from './contribution';

/** An invented status change. */
const status: StagedChange = {
    id: 'change-1',
    kind: 'status',
    current: {
        version: '8849182c-82ad-4088-a07f-48ead4180515::example.cdr::3',
        number: 3,
        queryable: true,
        modifiable: true,
        hasSubject: true,
        namespace: 'example.mrn',
        otherDetails: null,
    },
    status: { queryable: false, modifiable: true, namespace: 'example.mrn', subject: '' },
};

/** An invented amendment of a composition whose template has no field. */
const amendment: StagedChange = {
    id: 'change-2',
    kind: 'version',
    form: { template: 'example.note.v1', language: 'en', groups: [] },
    version: { uid: '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1', number: 1, name: 'Note', template: null },
    changeType: '250',
    values: { 'note/unknown': 'x' },
};

describe('a staged change', () => {
    it('posts the version it replaces and only what its form holds', () => {
        expect(postedChange(status)).toEqual({
            kind: 'status',
            version: status.kind === 'status' ? status.current.version : null,
            queryable: false,
            modifiable: true,
            namespace: 'example.mrn',
            subject: '',
        });
        expect(postedChange(amendment)).toEqual({
            kind: 'version',
            version: replacedVersion(amendment),
            changeType: '250',
            values: {},
        });
    });

    it('is committed with the change type of its kind', () => {
        expect([status, amendment].map(changeCode)).toEqual(['251', '250']);
    });

    it('reads only its own errors, under the names of its own form', () => {
        const errors = { 'changes.1.values.note/text': 'choice', 'changes.11.start': 'start', version: 'stale' };
        expect(changeErrors(errors, 1)).toEqual({ 'values.note/text': 'choice' });
        expect(changeErrors(errors, 0)).toEqual({});
    });
});
