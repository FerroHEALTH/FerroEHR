// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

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
        overview: 'Overview',
        dashboard: 'Dashboard',
        preferences: 'Preferences',
        help: 'Help',
    },
    status: {
        up: 'CDR up',
        down: 'CDR not answering',
    },
    notices: {
        pageExpired: 'The page expired. Please try again.',
        preferencesSaved: 'Your preferences are saved in this browser.',
    } as Record<string, string>,
    shortcuts: {
        general: 'General',
        search: 'Search',
        list: 'Keyboard shortcuts',
        sidebar: 'Show or hide the sidebar',
        close: 'Close a dialog or menu',
        dashboard: 'Dashboard',
        help: 'Help',
    },
    error: {
        forbidden: 'You do not have access to this page',
        forbiddenLine: 'The CDR does not grant your account this page. Ask an administrator for access.',
        notFound: 'This page does not exist',
        notFoundLine: 'The address may be wrong, or the page has moved.',
        unavailable: 'The CDR is not available',
        unavailableLine: 'The viewer could not reach the CDR. Try again in a moment.',
        back: 'Back to the dashboard',
    },
    failure: {
        forbidden: 'The CDR refused your account for this read.',
        refused: 'The CDR refused this read.',
        unreachable: 'The CDR could not be reached.',
        unreadable: 'The CDR answered something the viewer cannot read.',
        status: 'Status {status}',
    } as Record<string, string>,
    dashboard: {
        title: 'Dashboard',
        line: 'What the CDR holds right now.',
        ehrs: 'EHRs',
        ehrsLine: '+{count} this week, each one a patient record',
        compositions: 'Compositions',
        compositionsLine: '+{count} today, every version kept',
        templates: 'Templates',
        templatesLine: '{adl14} ADL 1.4 and {adl2} ADL 2',
        storedQueries: 'Stored queries',
        namespacesLine: '{count} namespaces',
        unread: 'Not read',
        committed: 'Compositions committed per day',
        committedLine: 'All EHRs, by commit time',
        committedSeries: 'Committed',
        committedSummary: '{total} composition versions committed in the last {days} days.',
        byNamespace: 'Stored queries by namespace',
        noNamespace: 'No namespace',
        noQueries: 'The CDR holds no stored query.',
    },
    preferences: {
        title: 'Preferences',
        siteZone: "The site's time zone, {zone}",
    },
    help: {
        about: 'Help',
        viewer: 'FerroEHR Viewer',
        version: 'Version',
        commit: 'Commit',
        built: 'Built',
        unnamed: 'Not named by this build',
        licence: 'Licence',
        organisation: 'Organisation',
        specifications: 'Specifications',
        specificationList:
            'openEHR RM 1.1.0; openEHR AM (ADL 1.4 and 2); openEHR ITS-REST 1.1.0; AQL 1.1.0; SMART App Launch 2.2.0',
        cdr: 'CDR',
        cdrVersion: 'FerroEHR {version}, ITS-REST {rest}',
        unreachable: 'Not reachable',
        components: 'Components',
        noNotes: 'The changelog has no summary of this release yet.',
        tasks: {
            dashboard: {
                title: 'Read the dashboard',
                description: 'What the CDR holds and what it took in each day.',
            },
            access: {
                title: 'Access and logging',
                description: 'Why every read is logged, and who sees your access.',
            },
            query: {
                title: 'Run your first query',
                description: 'AQL against the CDR over ITS-REST.',
            },
        },
        guides: {
            book: 'The FerroEHR book',
            viewer: 'Viewer guide',
            administration: 'Administration guide',
            api: 'REST API and OpenAPI',
            aql: 'AQL reference',
        },
    },
};

/** The shape every language's words take. */
export type Messages = typeof en;
