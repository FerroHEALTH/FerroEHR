// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Help.tsx` in English. */
export const help = {
    about: 'Help',
    viewer: 'FerroEHR Viewer',
    version: 'Version',
    state: 'Status',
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
    manufacturer: 'Manufacturer',
    name: 'Name',
    address: 'Postal address',
    contact: 'Contact',
    website: 'Website',
    noNotes: 'The changelog has no summary of this release yet.',
    tasks: {
        dashboard: {
            title: 'Read the overview',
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
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    help: 'Help',
};

declare module '@/lang/compose' {
    interface PageMessages {
        help: typeof help;
    }
    interface PageNav {
        help: string;
    }
}
