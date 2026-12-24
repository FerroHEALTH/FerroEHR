// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Card, CardContent, CardHeader, CardTitle, PageHeader } from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { PolicyChanges } from '@/components/PolicyChanges';
import { PolicyMembers } from '@/components/PolicyMembers';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { POLICY, type Policy, type VersionRow } from '@/lib/policy';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The page's props (`handlers::access_policy::version`). */
type Props = { number: number; version: Part<{ row: VersionRow; policy: Policy | null } | null> };

/** One version of the access policy as it was committed, and what it changed of the one before. */
export default function PolicyVersion({ number, version }: Readonly<Props>) {
    const t = useViewerMessages().policyVersions;
    const title = fill(t.titleOf, { number });
    const read = version.state === 'read' ? version.value : null;
    const changes = read?.row.changes ?? [];
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={title} description={read?.row.live ? t.liveLine : t.pastLine} />
                {version.state === 'failed' ? <FailureNote failure={version.failure} /> : null}
                {read?.policy ? <PolicyMembers policy={read.policy} past={!read.row.live} /> : null}
                {changes.length > 0 ? (
                    <Card>
                        <CardHeader>
                            <CardTitle>{fill(t.changesOf, { number })}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <PolicyChanges changes={changes} />
                        </CardContent>
                    </Card>
                ) : null}
            </div>
        </>
    );
}

PolicyVersion.layout = ({ number }: Props): FrameProps => ({
    crumbs: [
        { nav: 'accessPolicy' },
        { nav: 'policy', href: POLICY },
        { nav: 'versions', href: `${POLICY}/versions` },
        { title: String(number) },
    ],
});
