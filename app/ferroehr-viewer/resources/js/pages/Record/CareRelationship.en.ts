// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/CareRelationship.tsx` in English; the list's own words are in `Care.en.ts`. */
export const careRelationship = {
    title: 'Care relationship',
    back: 'All care relationships',
    none: 'None',
    created: 'Added',
    thisCarer: 'This carer',
    change: 'Change…',
    changeTitle: 'Change the care relationship',
    changeLine: 'Saves a new version. What you leave as it is stays as it is.',
    save: 'Save',
    kept: 'Stored as {value}. It stays unless you choose another.',
    end: 'End…',
    endTitle: 'End this care relationship?',
    endLine:
        '{carer} loses the access this relationship gives, from now on. If the access policy allows time after an end, that time still runs.',
    endConfirm: 'End relationship',
    remove: 'Remove…',
    removeLine: 'Written by mistake? Remove it. To close care that has finished, end it.',
    removeTitle: 'Remove this care relationship?',
    removeConfirmLine:
        'Only for one written by mistake. {carer} loses the access it gives at once. The CDR keeps the earlier versions.',
    removeConfirm: 'Remove relationship',
    stale: 'A newer version was saved since this page opened. Open the relationship again.',
    notBegun: 'This relationship has not begun, so it cannot be ended. Change its period or remove it.',
    outOfUse: 'This relationship is stored as inactive or abandoned, so it is not changed here.',
    endRefused:
        'The access policy did not accept this end, so the carer still has access. Remove the relationship to stop the access now.',
    errors: {
        roleMissing: 'This relationship holds no care role to replace.',
    } as Record<string, string>,
    refusals: {
        '403': 'Your role may not change this care relationship.',
        '422': 'The access policy does not accept this role or period.',
    } as Record<string, string>,
};

/** The page's name in the breadcrumbs. */
export const nav = {
    careRelationship: 'Care relationship',
};

/** What the shell says once after a write of this page. */
export const notices = {
    careChanged: 'The CDR saved the care relationship.',
    careEnded: 'The care relationship has ended.',
    careRemoved: 'The CDR removed the care relationship.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        careRelationship: typeof careRelationship;
    }
    interface PageNav {
        careRelationship: string;
    }
}
