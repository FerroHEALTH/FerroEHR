// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Overview.tsx` in English. */
export const server = {
    title: 'Server',
    line: "The CDR's state, profile and build, as it answered at {time}. Needs the ADMIN role.",
    lineUnread: "The CDR's state, profile and build. Needs the ADMIN role.",
    safeguards: 'Production safeguards',
    open: (n: number) => (n === 1 ? '1 open' : `${String(n)} open`),
    safeguard: 'Safeguard',
    state: 'State',
    acceptedBy: 'Accepted by',
    inConfiguration: 'The configuration',
    standings: { open: 'Open', accepted: 'Accepted', closed: 'Closed' } as Record<string, string>,
    names: {
        migrate_on_runtime_credential: 'A separate database credential for schema preparation',
        open_subject_namespace: 'A subject pseudonym namespace',
        audit_off: 'A durable audit trail',
        no_category_map: 'An audit category map',
        shared_cluster: 'A database cluster of its own for each domain',
        shared_credential: 'A database credential of its own for each domain',
        open_ehr_access_default: 'EHR access closed by default',
        auth_off: 'Authentication',
        rbac_off: 'Role-based access control',
        plaintext_listener: 'TLS on the listener',
        plaintext_audit_feed: 'TLS on the audit feed',
        plaintext_object_store: 'TLS to the object store',
        unverified_database: 'A verified database connection',
        merges_not_followed: 'The merges of the patient index',
        withdrawals_not_kept: 'The journal of withdrawals',
    } as Record<string, string>,
    status: 'Status',
    profile: 'Profile',
    profiles: { sandbox: 'Sandbox', production: 'Production' } as Record<string, string>,
    readiness: 'Readiness',
    states: { up: 'Up', degraded: 'Degraded', down: 'Down' } as Record<string, string>,
    /** The readiness of the CDR as a whole, one word for one state on every page. */
    readinessStates: { up: 'Ready', degraded: 'Ready, degraded', down: 'Not ready' } as Record<string, string>,
    phases: { booting: 'Booting', serving: 'Serving', draining: 'Draining' } as Record<string, string>,
    restApi: 'REST API',
    components: 'Components',
    noComponents: 'The CDR reports no components.',
    build: 'Build and licence',
    version: 'Version',
    commit: 'Git commit',
    built: 'Built',
    builtWith: '{date}, {rustc}',
    specProfile: 'Spec profile',
    specs: 'openEHR RM {rm}, ITS-REST {rest}, AQL {aql}',
    licence: 'Licence',
    noLicence: 'No licence file, BUSL-1.1 terms',
    licensed: '{use}, {licensee}, to {date}',
    support: 'Support period',
    supports: {
        supported: 'Fixes until {date}',
        ended: 'Fixes ended {date}',
        unreleased: 'Not a release',
    } as Record<string, string>,
};

/** The page's names in the sidebar and the breadcrumbs. */
export const nav = {
    server: 'Server',
    serverOverview: 'Overview',
};

declare module '@/lang/compose' {
    interface PageMessages {
        server: typeof server;
    }
    interface PageNav {
        server: string;
        serverOverview: string;
    }
}
