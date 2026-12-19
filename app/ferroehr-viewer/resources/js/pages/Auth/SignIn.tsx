// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { SignInPage, type BasicSignIn, type SignInMethods, type SignInProvider } from '@ferrohealth/ui';
import { Head, useForm, usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { useAuthFrame } from '@/lib/auth';

/** The ways the sign-in page offers (`sign_in::Offer`). */
type Offer = { provider: boolean; basic: boolean };

/** Sign in, through FerroSMART, with a CDR account where the viewer offers one, or both. */
export default function SignIn({ offer }: Readonly<{ offer: Offer }>) {
    const t = useViewerMessages();
    const { site } = usePage().props;
    const form = useForm({ username: '', password: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const refused = errors.account ?? errors.username ?? errors.password;
    const provider: SignInProvider = { name: t.provider, href: '/login' };
    const basic: BasicSignIn = {
        onSubmit: ({ username, secret }) => {
            form.transform(() => ({ username, password: secret }));
            form.post('/sign-in', { onFinish: () => form.reset('password') });
        },
        error: refused ? (t.account[refused] ?? refused) : undefined,
        processing: form.processing,
    };
    // The page draws only what the viewer offers: the provider where `[oidc]` is set, the form where
    // `[sign_in] basic` is, and the server refuses to start with neither.
    const methods: SignInMethods =
        offer.provider && offer.basic ? { provider, basic } : offer.provider ? { provider } : { basic };
    return (
        <>
            <Head title={t.product} />
            <SignInPage {...useAuthFrame()} hint={t.signInHint} organisation={site?.organisation ?? ''} {...methods} />
        </>
    );
}
