// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { grants } from '@/pages/Access/Grants.en';
import { registers } from '@/pages/Access/Registers.en';
import { role } from '@/pages/Access/Role.en';
import { audit } from '@/pages/Audit/Trail.en';
import { dashboard } from '@/pages/Dashboard.en';
import { error } from '@/pages/Error.en';
import { help } from '@/pages/Help.en';
import { parties } from '@/pages/Parties.en';
import { party } from '@/pages/Party.en';
import { partyForm } from '@/pages/PartyForm.en';
import { patients } from '@/pages/Patients.en';
import { importExtract } from '@/pages/Patients/ImportExtract.en';
import { newEhr } from '@/pages/Patients/NewEhr.en';
import { preferences } from '@/pages/Preferences.en';
import { query } from '@/pages/Queries/Aql.en';
import { build } from '@/pages/Queries/Build.en';
import { cohort } from '@/pages/Queries/Cohort.en';
import { stored } from '@/pages/Queries/Stored.en';
import { access } from '@/pages/Record/Access.en';
import { accessLog } from '@/pages/Record/AccessLog.en';
import { accessLogEntry } from '@/pages/Record/AccessLogEntry.en';
import { care } from '@/pages/Record/Care.en';
import { composition } from '@/pages/Record/Composition.en';
import { compositionEdit } from '@/pages/Record/CompositionEdit.en';
import { compositions } from '@/pages/Record/Compositions.en';
import { contributions } from '@/pages/Record/Contributions.en';
import { legalMarks } from '@/pages/Record/LegalMarks.en';
import { directory } from '@/pages/Record/Directory.en';
import { medication } from '@/pages/Record/Medication.en';
import { newComposition } from '@/pages/Record/NewComposition.en';
import { problems } from '@/pages/Record/Problems.en';
import { refused } from '@/pages/Record/Refused.en';
import { results } from '@/pages/Record/Results.en';
import { ehrStatus } from '@/pages/Record/Status.en';
import { summary } from '@/pages/Record/Summary.en';
import { tags } from '@/pages/Record/Tags.en';
import { versions } from '@/pages/Record/Versions.en';
import { retention } from '@/pages/Retention/Index.en';
/** The viewer's own words in English; the shell's words come from `@ferrohealth/ui`. */
export const en = {
    product: 'FerroEHR Viewer',
    provider: 'FerroSMART',
    signInHint: 'The clinical data repository of your organisation. Access is logged.',
    signedOutLine: 'Your session ended and this browser holds none of its pages.',
    expiredLine: 'You were inactive for too long, so the session ended.',
    via: {
        provider: 'Signed in with FerroSMART',
        account: 'CDR account',
    },
    account: {
        account: 'The CDR did not accept this user name and password.',
        unavailable: 'The CDR could not check the account. Try again in a moment.',
        username: 'Enter the user name of your CDR account.',
        password: 'Enter the password of your CDR account.',
    } as Record<string, string>,
    nav: {
        access: 'Access',
        accessEdit: 'Edit access settings',
        accessLog: 'Access log',
        accessLogEntry: 'Entry',
        accessPolicy: 'Access policy',
        aql: 'AQL',
        audit: 'Audit trail',
        build: 'Build',
        care: 'Care',
        cohort: 'Cohort',
        compositions: 'Compositions',
        console: 'Console',
        contributions: 'Contributions',
        dashboard: 'Overview',
        directory: 'Directory',
        editComposition: 'Edit as a new version',
        editDirectory: 'Edit the directory',
        editParty: 'Edit',
        grants: 'Roles and grants',
        help: 'Help',
        importExtract: 'Import EHR Extract',
        legalMarks: 'Legal marks',
        medication: 'Medication',
        newComposition: 'New composition',
        newEhr: 'New EHR',
        newParty: 'New party',
        overview: 'Overview',
        parties: 'Parties',
        party: 'Party',
        patients: 'Patients',
        preferences: 'Preferences',
        problems: 'Problems',
        queries: 'Queries',
        query: 'Query',
        record: 'Record',
        records: 'Records',
        registers: 'Registers',
        results: 'Results',
        retention: 'Retention',
        status: 'Status',
        storedQueries: 'Stored queries',
        tags: 'Tags',
        versions: 'Versions',
    },
    status: {
        up: 'CDR up',
        down: 'CDR not answering',
    },
    foot: {
        line: 'FerroEHR Viewer {version}, made by {manufacturer}',
        about: 'About',
    },
    sandbox: {
        title: 'Sandbox:',
        open: { one: '{count} production safeguard is open.', other: '{count} production safeguards are open.' },
        rule: 'This deployment must not hold real patient data.',
    },
    notices: {
        justificationEnded: 'You closed the record you opened on a reason.',
        accessSaved: 'The CDR saved the new version of the access settings.',
        careAdded: 'The CDR added the care relationship.',
        compositionCreated: 'The CDR committed the composition.',
        compositionHeld: 'The CDR holds the composition from the person.',
        compositionReleased: 'The CDR released the composition to the person.',
        compositionSaved: 'The CDR saved the new version of the composition.',
        directoryRestored: 'The CDR saved the older version as a new one.',
        directorySaved: 'The CDR saved the new version of the directory.',
        ehrCreated: 'The CDR created the EHR.',
        ehrDeleted: 'The CDR deleted the EHR.',
        extractImported: 'The CDR imported the EHR Extract.',
        objectionRecorded: 'The CDR recorded the objection.',
        grantGiven: 'The CDR gave the role.',
        pageExpired: 'The page expired. Please try again.',
        partOfRefused: 'The CDR created the party but refused its part of. Choose it again here.',
        partyCreated: 'The CDR created the party.',
        partySaved: 'The CDR saved the new version of the party.',
        preferencesSaved: 'Your preferences are saved in this browser.',
        querySaved: 'The CDR saved the stored query.',
        queryVersionDeleted: 'The CDR deleted the stored query version.',
        restrictionLifted: 'The CDR lifted the restriction.',
        restrictionPlaced: 'The CDR placed the restriction.',
        statusSaved: 'The CDR saved the new version of the EHR status.',
        tagRemoved: 'The CDR removed the tag.',
        tagSet: 'The CDR set the tag.',
    } as Record<string, string>,
    shortcuts: {
        general: 'General',
        search: 'Search',
        list: 'Keyboard shortcuts',
        sidebar: 'Show or hide the sidebar',
        close: 'Close a dialog or menu',
        dashboard: 'Overview',
        help: 'Help',
    },
    failure: {
        forbidden: 'The CDR refused your account for this read.',
        refused: 'The CDR refused this read.',
        unreachable: 'The CDR could not be reached.',
        unreadable: 'The CDR answered something the viewer cannot read.',
        status: 'Status {status}',
        forbiddenWrite: 'The CDR refused your account for this change.',
        refusedWrite: 'The CDR refused this change.',
        unreachableWrite: 'The CDR could not be reached, so nothing changed.',
        unreadableWrite: 'The CDR answered something the viewer cannot read.',
    } as Record<string, string>,
    record: {
        views: 'Views of this record',
        noCard: 'No demographics',
        born: 'born {date}',
        bornAged: 'born {date} ({age})',
        subject: 'Subject',
        subjectLabel: 'the subject id of EHR {ehr}',
        revealRefused: 'The CDR did not reveal the subject id.',
        ehr: 'EHR',
        queryable: 'Queryable',
        notQueryable: 'Not queryable',
        modifiable: 'Modifiable',
        notModifiable: 'Not modifiable',
        logged: 'Your view is logged',
        readable: 'You see what the CDR lets you read. It does not say when it leaves something out.',
        cut: 'Only the newest {count} were read. The record holds more.',
        holds: 'You opened this record on a reason, until {until}',
        holdsLine: 'Purpose: {purpose}. Every access until then is logged with your reason.',
        holdsEnd: 'End now',
        copyEhrId: 'Copy EHR id',
        copied: 'The EHR id is on the clipboard.',
        delete: 'Delete EHR…',
        launch: 'Open in {app}',
        launchFailed: 'The app could not be launched',
        launchUnknown: 'This app is not offered here.',
        deleteTitle: 'Delete this EHR?',
        deleteLine: 'This removes the EHR and all {count} compositions, their versions and the directory, for good.',
        deleteConfirm: 'Delete EHR',
        deleteType: 'Type the first 8 characters of the EHR id:',
        deleteRole: "Needs the CDR's admin API and ADMIN role. The deletion is recorded in the audit trail.",
    },
    hold: {
        title: 'Hold a composition from the person',
        line: 'EHDS Art. 3(3). The person sees the composition once you release it or the hold ends.',
        confirm: 'Hold composition',
        composition: 'Composition',
        compositionError: 'Choose the composition to hold.',
        basis: 'Basis',
        basisError: 'Say why the composition is held, in at most 500 characters.',
        until: 'Until',
        untilLine: 'The last day of the hold. Empty holds it as long as the CDR allows.',
        untilError: "This day has no start in the site's time zone.",
    },
    composeForm: {
        required: 'Required',
        none: 'None',
        yes: 'Yes',
        no: 'No',
        between: '{min} to {max}',
        atLeast: 'At least {min}',
        unitOf: 'Unit of {field}',
        atMost: 'At most {max}',
        statusOf: 'Status of {field}',
        statuses: {
            '=': '= exactly',
            '<': '< less than',
            '>': '> more than',
            '<=': '≤ at most',
            '>=': '≥ at least',
            '~': '~ about',
        } as Record<string, string>,
        goes: 'A new value drops: {parts}.',
        cleared: 'Will be saved without this value. {entry} itself stays.',
        clearedParts: 'Also goes: {parts}.',
        clearedCluster: '{cluster} goes too when nothing is left in it.',
        clearedRequired: 'The template asks for this value as long as {cluster} holds anything.',
        mandatory: 'This value is required, so it cannot be left empty.',
        // The bounds of an interval, and the kinds of value of an element that takes several.
        from: 'from',
        to: 'to',
        valueKinds: {
            DV_BOOLEAN: 'yes or no',
            DV_CODED_TEXT: 'from a list',
            DV_COUNT: 'whole number',
            DV_DATE: 'date',
            DV_DATE_TIME: 'date and time',
            DV_DURATION: 'duration',
            DV_EHR_URI: 'link into a record',
            DV_IDENTIFIER: 'identifier',
            DV_MULTIMEDIA: 'file',
            DV_ORDINAL: 'from a scale',
            DV_PARSABLE: 'structured text',
            DV_PROPORTION: 'proportion',
            DV_QUANTITY: 'number with unit',
            DV_SCALE: 'from a scale',
            DV_TEXT: 'text',
            DV_TIME: 'time',
            DV_URI: 'link',
        } as Record<string, string>,
        // An element holds one kind of value, and another field has it.
        taken: {
            held: 'This element has a value of another kind. Clear that one to fill this one.',
            locked: 'This element has a value of another kind, which this form cannot change.',
        },
        // Why a field has no control.
        locks: {
            kind: 'This form cannot write a value of this kind.',
            otherKind: 'The stored value is of another kind than this field.',
            unlisted: 'The stored value is not in the list of the template.',
            part: 'The stored value has a part this form cannot show, such as half a second.',
            place: 'This form cannot tell where this value stands in the composition.',
            twin: 'The template has this field twice, and a stored value does not say which one it is. Use the first.',
        } as Record<string, string>,
        stays: 'It stays as it is.',
        more: {
            one: '{count} more stored value is not shown here. It stays as it is.',
            other: '{count} more stored values are not shown here. They stay as they are.',
        },
        // The parts of a value a field asks apart, by FLAT suffix.
        suffixes: {
            assigner: 'assigner',
            code: 'code',
            day: 'days',
            denominator: 'denominator',
            formalism: 'formalism',
            hour: 'hours',
            id: 'id',
            issuer: 'issuer',
            minute: 'minutes',
            month: 'months',
            numerator: 'numerator',
            other: 'other',
            second: 'seconds',
            type: 'type',
            value: 'text',
            week: 'weeks',
            year: 'years',
        } as Record<string, string>,
        // The kinds of a proportion, by their name in the Web Template.
        kinds: {
            ratio: 'ratio',
            unitary: 'out of 1',
            percent: 'percent',
            fraction: 'fraction',
            integer_fraction: 'whole number and fraction',
        } as Record<string, string>,
        // The RM attributes of a value, by name.
        attributes: {
            feeder_audit: 'feeder audit',
            links: 'links',
            accuracy: 'accuracy',
            accuracy_is_percent: 'accuracy in percent',
            charset: 'character set',
            encoding: 'encoding',
            formatting: 'formatting',
            hyperlink: 'hyperlink',
            language: 'language',
            mappings: 'term mappings',
            normal_range: 'normal range',
            normal_status: 'normal status',
            null_flavour: 'the reason it is empty',
            other_reference_ranges: 'other reference ranges',
            precision: 'precision',
            preferred_term: 'preferred term',
            units_display_name: 'unit name (with a new unit)',
            units_system: 'unit system (with a new unit)',
        } as Record<string, string>,
        valueErrors: {
            decimal: 'Enter a number.',
            integer: 'Enter a whole number.',
            boolean: 'Pick yes or no.',
            choice: 'Pick a value from the list.',
            locked: 'The form cannot write this value.',
            required: 'This value cannot be left empty.',
            taken: 'An element has one kind of value. Clear the other one first.',
            unplaced: 'The form cannot tell where this change belongs, so it saved nothing.',
        } as Record<string, string>,
    },
    // The words of each page, from the page's own file, in name order.
    access,
    accessLog,
    accessLogEntry,
    audit,
    build,
    care,
    cohort,
    composition,
    compositionEdit,
    compositions,
    contributions,
    dashboard,
    directory,
    ehrStatus,
    error,
    grants,
    help,
    importExtract,
    legalMarks,
    medication,
    newComposition,
    newEhr,
    parties,
    party,
    partyForm,
    patients,
    preferences,
    problems,
    query,
    refused,
    registers,
    results,
    retention,
    role,
    stored,
    summary,
    tags,
    versions,
};

/** The shape every language's words take. */
export type Messages = typeof en;
