// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { CareEvent } from '@/components/EventFields';
import type { StatusChange } from '@/components/StatusFields';

import { instant } from './minute';
import { postedValues, statedPrecision, type Values } from './form';
import type { EditedVersion, EhrStatusView, FormInput, LifecycleStates, Part, TemplateForm } from '@/types/view';

/** A change staged in the browser until its contribution is committed; `id` holds while the list changes. */
export type StagedChange = { id: string } & (
    | { kind: 'creation'; form: TemplateForm; event: CareEvent; values: Values }
    | {
          kind: 'version';
          form: TemplateForm;
          version: EditedVersion;
          changeType: string;
          lifecycle: string;
          values: Values;
      }
    | {
          kind: 'status';
          current: EhrStatusView;
          states: Part<LifecycleStates> | null;
          lifecycle: string;
          status: StatusChange;
      }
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
                lifecycle: change.lifecycle,
                values: postedValues(change.form, change.values),
            };
        case 'status':
            return {
                kind: change.kind,
                version: change.current.version ?? '',
                lifecycle: change.lifecycle,
                ...change.status,
            };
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

/** Whether the CDR refused the change with the errors `errors`, by itself or by a value its template does not allow. */
export function isRefused(errors: Partial<Record<string, string>>): boolean {
    return errors.refused !== undefined || Object.values(errors).includes('unlisted');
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

/** One datum of a FLAT document: its key and its value in JSON. */
type FlatLine = { key: string; json: string };

/** The letters of an ISO 8601 duration by the input of each part, a day's parts apart. */
const DURATION = {
    date: { year: 'Y', month: 'M', week: 'W', day: 'D' },
    time: { hour: 'H', minute: 'M', second: 'S' },
};

/** The decimal mark numbers are typed with in `locale` (Unicode CLDR, `decimal`). */
export function decimalMark(locale: string): string {
    const parts = new Intl.NumberFormat(locale).formatToParts(1.5);
    return parts.find((part) => part.type === 'decimal')?.value ?? '.';
}

/**
 * The JSON of `text`, typed in `input`: a number and a yes or no as such, any other as a text. A
 * number of another notation stays the text it is, since the server refuses it.
 */
function jsonOf(input: FormInput, text: string, mark: string): string {
    if (input.kind === 'BOOLEAN') return text;
    if (['INTEGER', 'COUNT'].includes(input.kind) && /^-?\d+$/.test(text)) return text;
    const [whole = '', rest, ...more] = text.split(mark);
    const isDecimal = /^-?\d+$/.test(whole) && (rest === undefined || /^\d+$/.test(rest)) && more.length === 0;
    if (['DECIMAL', 'QUANTITY'].includes(input.kind) && isDecimal) return String(Number(`${whole}.${rest ?? '0'}`));
    return JSON.stringify(text);
}

/** The one text of a duration whose parts `texts` hold, by the suffix of their inputs. */
function durationText(texts: Map<string | null, string>): string {
    const parts = (letters: Record<string, string>) =>
        Object.entries(letters)
            .map(([part, letter]) => (texts.has(part) ? `${texts.get(part)}${letter}` : ''))
            .join('');
    const time = parts(DURATION.time);
    return `P${parts(DURATION.date)}${time === '' ? '' : `T${time}`}`;
}

/**
 * What a composition's change writes, as the server writes it in FLAT (`views::form::Field::write`), in
 * the template's order. `mark` is the decimal mark the numbers are typed with.
 */
export function flatLines(form: TemplateForm, values: Values, mark: string): FlatLine[] {
    const posted = postedValues(form, values);
    return form.groups
        .flatMap((group) => group.fields)
        .flatMap((field): FlatLine[] => {
            const given = [...field.inputs, ...(field.status ? [field.status] : [])]
                .map((input) => ({ input, text: (posted[input.key] ?? '').trim() }))
                .filter(({ text }) => text !== '');
            if (given.length === 0) return [];
            if (field.rmType === 'DV_DURATION') {
                const texts = new Map(given.map(({ input, text }) => [input.suffix, text]));
                return [{ key: field.key, json: JSON.stringify(durationText(texts)) }];
            }
            const precision = statedPrecision(field, posted, mark);
            const isCoded = field.rmType === 'DV_ORDINAL' || field.rmType === 'DV_SCALE';
            return [
                ...given.map(({ input, text }) => ({
                    key: isCoded && input.suffix === null ? `${field.key}|code` : input.key,
                    json: jsonOf(input, text, mark),
                })),
                ...(precision === null ? [] : [{ key: `${field.key}|precision`, json: String(precision) }]),
            ];
        });
}
