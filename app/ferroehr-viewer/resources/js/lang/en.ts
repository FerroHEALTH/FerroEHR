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
import { directory } from '@/pages/Record/Directory.en';
import { medication } from '@/pages/Record/Medication.en';
import { newComposition } from '@/pages/Record/NewComposition.en';
import { problems } from '@/pages/Record/Problems.en';
import { results } from '@/pages/Record/Results.en';
import { ehrStatus } from '@/pages/Record/Status.en';
import { summary } from '@/pages/Record/Summary.en';
import { tags } from '@/pages/Record/Tags.en';
import { versions } from '@/pages/Record/Versions.en';
import { retention } from '@/pages/Retention/Index.en';
import { serverActivity } from '@/pages/Server/Activity.en';
import { serverApi } from '@/pages/Server/Api.en';
import { serverHealth } from '@/pages/Server/Health.en';
import { serverIdentity } from '@/pages/Server/Identity.en';
import { serverIntegrity } from '@/pages/Server/Integrity.en';
import { serverLogging } from '@/pages/Server/Logging.en';
import { serverMetrics } from '@/pages/Server/Metrics.en';
import { server } from '@/pages/Server/Overview.en';
import { serverRepository } from '@/pages/Server/Repository.en';
import { settings } from '@/pages/Settings.en';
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
        server: 'Server',
        serverActivity: 'Activity',
        serverApi: 'API and SMART',
        serverHealth: 'Health',
        serverIdentity: 'Identity feed',
        serverIntegrity: 'Integrity',
        serverLogging: 'Logging',
        serverMetrics: 'Metrics',
        serverOverview: 'Overview',
        serverRepository: 'Repository',
        settings: 'Settings',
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
        review: 'Review',
    },
    notices: {
        accessSaved: 'The CDR saved the new version of the access settings.',
        careAdded: 'The CDR added the care relationship.',
        compositionCreated: 'The CDR committed the composition.',
        compositionHeld: 'The CDR holds the composition from the person.',
        compositionSaved: 'The CDR saved the new version of the composition.',
        directoryRestored: 'The CDR saved the older version as a new one.',
        directorySaved: 'The CDR saved the new version of the directory.',
        ehrCreated: 'The CDR created the EHR.',
        ehrDeleted: 'The CDR deleted the EHR.',
        extractImported: 'The CDR imported the EHR Extract.',
        filterReset: 'The CDR logs with its configured filter again.',
        filterSaved: 'The CDR logs with the new filter.',
        messageRetried: 'The CDR applies the message again.',
        messageSettled: 'The message is settled.',
        pageExpired: 'The page expired. Please try again.',
        partOfRefused: 'The CDR created the party but refused its part of. Choose it again here.',
        partyCreated: 'The CDR created the party.',
        partySaved: 'The CDR saved the new version of the party.',
        preferencesSaved: 'Your preferences are saved in this browser.',
        querySaved: 'The CDR saved the stored query.',
        queryVersionDeleted: 'The CDR deleted the stored query version.',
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
        copyEhrId: 'Copy EHR id',
        copied: 'The EHR id is on the clipboard.',
        delete: 'Delete EHR…',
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
        valueErrors: {
            decimal: 'Enter a number.',
            integer: 'Enter a whole number.',
            boolean: 'Pick yes or no.',
            choice: 'Pick a value from the list.',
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
    registers,
    results,
    retention,
    role,
    server,
    serverActivity,
    serverApi,
    serverHealth,
    serverIdentity,
    serverIntegrity,
    serverLogging,
    serverMetrics,
    serverRepository,
    settings,
    stored,
    summary,
    tags,
    versions,
};

/** The shape every language's words take. */
export type Messages = typeof en;
