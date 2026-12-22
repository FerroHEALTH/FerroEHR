// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { CareEvent } from '@/components/EventFields';
import type { StatusChange } from '@/components/StatusFields';

import { instant } from './minute';
import { postedValues, type Values } from './template-values';
import type { EditedVersion, EhrStatusView, TemplateForm } from '@/types/view';

/** A change staged in the browser until its contribution is committed; `id` holds while the list changes. */
export type StagedChange = { id: string } & (
    | { kind: 'creation'; form: TemplateForm; event: CareEvent; values: Values }
    | { kind: 'version'; form: TemplateForm; version: EditedVersion; changeType: string; values: Values }
    | { kind: 'status'; current: EhrStatusView; status: StatusChange }
);

/** The change as the commit posts it (`handlers::contribute::Staged`). */
export function postedChange(change: StagedChange) {
    switch (change.kind) {
        case 'creation':
            return {
                kind: change.kind,
                template: change.form.template,
                start: instant(change.event.start),
                setting: change.event.setting,
                values: postedValues(change.form, change.values),
            };
        case 'version':
            return {
                kind: change.kind,
                version: change.version.uid,
                changeType: change.changeType,
                values: postedValues(change.form, change.values),
            };
        case 'status':
            return { kind: change.kind, version: change.current.version ?? '', ...change.status };
    }
}

/** The errors of the change at `index`, each under the name its own form gives the field. */
export function changeErrors(errors: Partial<Record<string, string>>, index: number): Partial<Record<string, string>> {
    const prefix = `changes.${index}.`;
    return Object.fromEntries(
        Object.entries(errors)
            .filter(([key]) => key.startsWith(prefix))
            .map(([key, code]) => [key.slice(prefix.length), code]),
    );
}

/** The openEHR code of the change type a staged change is committed with. */
export function changeCode(change: StagedChange): string {
    if (change.kind === 'creation') return '249';
    return change.kind === 'version' ? change.changeType : '251';
}

/** The version a staged change replaces, and the versions the picker therefore leaves out. */
export function replacedVersion(change: StagedChange): string | null {
    if (change.kind === 'creation') return null;
    return change.kind === 'version' ? change.version.uid : change.current.version;
}

/** The FLAT keys a composition's change writes, each with its text, in the template's order. */
export function flatLines(form: TemplateForm, values: Values): { key: string; text: string }[] {
    return Object.entries(postedValues(form, values))
        .filter(([, text]) => text.trim() !== '')
        .map(([key, text]) => ({ key, text }));
}
