// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { buttonVariants, PageHeader } from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { PolicyMembers } from '@/components/PolicyMembers';
import { useViewerMessages } from '@/lang';
import { POLICY, type Policy } from '@/lib/policy';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The access policy page: the members of the `ACCESS_POLICY` the CDR evaluates on every request. */
export default function AccessPolicyPage({ policy }: Readonly<{ policy: Part<Policy | null> }>) {
    const t = useViewerMessages().accessPolicy;
    const committed = policy.state === 'read' && policy.value !== null;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        committed ? (
                            <Link href={`${POLICY}/edit`} className={buttonVariants()}>
                                {t.edit}
                            </Link>
                        ) : undefined
                    }
                    secondary={
                        committed ? (
                            <Link href={`${POLICY}/versions`} className={buttonVariants({ variant: 'outline' })}>
                                {t.versions}
                            </Link>
                        ) : undefined
                    }
                />
                {policy.state === 'failed' ? (
                    <FailureNote failure={policy.failure} />
                ) : policy.value === null ? (
                    <p className="text-muted-foreground text-sm">{t.none}</p>
                ) : (
                    <PolicyMembers policy={policy.value} />
                )}
            </div>
        </>
    );
}

AccessPolicyPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'accessPolicy' }, { nav: 'policy' }] });
