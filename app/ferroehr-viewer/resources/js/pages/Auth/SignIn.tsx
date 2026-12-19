// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { SignInPage } from '@ferrohealth/ui';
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
    return (
        <>
            <Head title={t.product} />
            <SignInPage
                {...useAuthFrame()}
                hint={t.signInHint}
                organisation={site?.organisation ?? ''}
                provider={{ name: t.provider, href: '/login' }}
                basic={
                    offer.basic
                        ? {
                              onSubmit: ({ username, secret }) => {
                                  form.transform(() => ({ username, password: secret }));
                                  form.post('/sign-in', { onFinish: () => form.reset('password') });
                              },
                              error: refused ? (t.account[refused] ?? refused) : undefined,
                              processing: form.processing,
                          }
                        : undefined
                }
            />
        </>
    );
}
