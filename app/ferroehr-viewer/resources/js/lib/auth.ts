// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { AuthLanguage, AuthProduct } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';

import { languages } from '@/lang';
import { product } from '@/lib/brand';
import { changeLanguage } from '@/lib/session';

/** What every page without a signed-in user shares: the product and the language choice. */
export function useAuthFrame(): { product: AuthProduct; language: AuthLanguage } {
    const { locale } = usePage().props;
    return {
        product: { name: product.name, logo: product.logo },
        language: { languages, language: locale ?? 'en', onLanguageChange: changeLanguage },
    };
}

/** `route` carrying `back`, the viewer's page a sign-in returns to, when there is one; the server checks it. */
export function returning(route: string, back: string | null): string {
    return back === null ? route : `${route}?${new URLSearchParams({ return: back }).toString()}`;
}
