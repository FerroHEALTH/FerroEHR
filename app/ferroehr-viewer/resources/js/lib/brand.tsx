// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ProductMark, type FamilyProduct, type ShellProduct } from '@ferrohealth/ui';

import type { Sibling } from '@/types/global';

/** Each product's name, as the family writes it. */
const NAMES: Record<FamilyProduct, string> = {
    ferrobridge: 'FerroBRIDGE',
    ferroehr: 'FerroEHR',
    ferrofed: 'FerroFED',
    ferropix: 'FerroPIX',
    ferrosmart: 'FerroSMART',
    ferrotask: 'FerroTASK',
    ferroterm: 'FerroTERM',
};

/** A product of the family as the switcher lists it. */
function family(id: FamilyProduct, href: string): ShellProduct {
    return { id, name: NAMES[id], logo: <ProductMark product={id} />, href };
}

/** FerroEHR as the shell names it. */
export const product: ShellProduct = family('ferroehr', '/');

/** The products the site runs, FerroEHR first, for the switcher. */
export function siblings(products: readonly Sibling[]): ShellProduct[] {
    return [product, ...products.map((sibling) => family(sibling.id, sibling.url))];
}
