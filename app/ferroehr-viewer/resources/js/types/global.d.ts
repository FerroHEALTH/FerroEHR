// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { DateFormat, Density, FamilyProduct } from '@ferrohealth/ui';

import type { NavKey } from '@/lang';
import type { Reach } from '@/lib/reach';
import type { CdrState } from '@/types/view';

/** A FerroHEALTH product the site runs, for the product switcher (`config::Sibling`). */
export type Sibling = { id: Exclude<FamilyProduct, 'ferroehr'>; url: string };

/** The user's choices, kept in this browser (`preferences::Preferences`). */
export type Preferences = {
    language: 'en' | 'nl' | null;
    density: Density;
    dateFormat: DateFormat;
    timeZone: string | null;
    singleKeyShortcuts: boolean;
    /** The purpose of use the user declares, else the configured one. */
    purpose: string | null;
};

/** The props every page shares (`HandleInertiaRequests::share`). Optional: an error page may lack one. */
export type SharedProps = {
    locale: 'en' | 'nl';
    preferences: Preferences;
    product: { version: string; manufacturer: string };
    site: { organisation: string; profile_url?: string; products: Sibling[]; time_zone: string; territory?: string };
    /** The user; `key` is the same for the same user and says nothing of who that is (`views::user::User`). */
    user: { name: string | null; via: 'provider' | 'account'; key: string | null } | null;
    session: { secondsLeft: number } | null;
    notice: string | null;
    requestId: string | null;
    cdr: CdrState | null;
    /** What the user's role and scopes reach, `null` when the CDR did not say. */
    reach: Reach | null;
    /** The SMART apps a record offers to launch (`launch::Offer`). */
    launchApps: { name: string; clientId: string }[];
    /** The reason that holds for the record on the page (`views::justification::Holding`); its end in seconds. */
    justification: { purpose: string; ends: number } | null;
};

/** One step of a page's breadcrumb: a sidebar page by its message, or a record by its own name. */
export type FrameCrumb = { href?: string } & ({ nav: NavKey } | { title: string });

/** What a page tells the viewer frame: its place in the breadcrumb. */
export type FrameProps = { crumbs: FrameCrumb[] };

declare module '@inertiajs/core' {
    export interface InertiaConfig {
        sharedPageProps: SharedProps;
        layoutProps: FrameProps;
    }
}
