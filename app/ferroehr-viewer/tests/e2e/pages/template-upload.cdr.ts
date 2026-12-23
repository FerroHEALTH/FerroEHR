// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, json, post, problem, type Answer } from '../answer.ts';

/**
 * An uploaded template as the CDR answers its content: a template it stores, an id it holds, a file
 * that is no template, and an account without the right to store one.
 */
export const answers: Answer[] = [
    post('openehr/v1/definition/template/adl1.4', ({ body }) => {
        if (body.includes('Example held.v1'))
            return problem({
                status: 409,
                title: 'Conflict',
                detail: 'the template Example held.v1 is stored already',
            });
        if (body.includes('Example forbidden.v1'))
            return problem({ status: 403, title: 'Forbidden', detail: 'the role does not allow this operation' });
        if (!body.includes('<template'))
            return problem({
                status: 400,
                title: 'Bad Request',
                detail: 'the payload is no operational template: the document has no root element',
            });
        return fixture('template-uploaded.json', 201);
    }),
    post('openehr/v1/definition/template/adl2', () =>
        json({ template_id: 'openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0' }, 201),
    ),
];
