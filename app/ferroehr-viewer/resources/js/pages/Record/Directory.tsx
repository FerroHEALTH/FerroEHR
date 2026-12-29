// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    Field,
    FieldError,
    FieldLabel,
    Input,
    KeyText,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    TreeNav,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { useCommitter } from '@/lib/committer';
import { keyAt, pathOf } from '@/lib/directory';
import { archivedSince, compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { DirectoryView, Failure, FolderRow, Part, PatientRow, Revision } from '@/types/view';

/** The versions listed before Show older versions. */
const FIRST_VERSIONS = 3;

/** The page's props (`handlers::directory::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    directory: Part<DirectoryView | null>;
    /** How the read of the compositions' names failed, when it did. */
    unnamed: Failure | null;
    /** The position of the folder shown, empty for the root. */
    folder: string;
    /** Whether the page shows an older version. */
    older: boolean;
    revisions: Part<Revision[]>;
    now: string;
};

/** The folder tree with each folder's count, and the search for one folder by its path of names. */
function Folders({
    folders,
    selected,
    hrefOf,
}: Readonly<{ folders: FolderRow[]; selected: string; hrefOf: (key: string) => string }>) {
    const t = useViewerMessages().directory;
    const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
    const [path, setPath] = useState(pathOf(folders, selected));
    const [missing, setMissing] = useState(false);
    const isBelow = (folder: FolderRow, key: string) =>
        folder.key !== key && (key === '' || folder.key.startsWith(`${key}.`));
    const rows = folders
        .filter((folder) => ![...closed].some((key) => isBelow(folder, key)))
        .map((folder) => ({
            id: folder.key,
            label: folder.name,
            href: hrefOf(folder.key),
            depth: folder.depth,
            current: folder.key === selected,
            count: folder.references.length,
            ...(folders.some((other) => isBelow(other, folder.key)) ? { open: !closed.has(folder.key) } : {}),
        }));
    const toggle = (key: string) =>
        setClosed((before) => {
            const next = new Set(before);
            if (!next.delete(key)) next.add(key);
            return next;
        });
    const show = (event: FormEvent) => {
        event.preventDefault();
        const key = keyAt(folders, path);
        setMissing(key === null);
        if (key !== null) router.get(hrefOf(key), {}, { preserveScroll: true });
    };
    return (
        <>
            <Card className="py-2">
                <CardContent className="px-2">
                    <TreeNav label={t.folders} rows={rows} onToggle={toggle} />
                </CardContent>
            </Card>
            <form onSubmit={show} noValidate>
                <Field data-invalid={missing ? true : undefined}>
                    <FieldLabel htmlFor="folder-path">{t.path}</FieldLabel>
                    <div className="flex gap-2">
                        <Input
                            id="folder-path"
                            className="font-mono"
                            autoComplete="off"
                            value={path}
                            onChange={(event) => setPath(event.target.value)}
                            aria-invalid={missing ? true : undefined}
                        />
                        <Button type="submit" variant="outline">
                            {t.pathShow}
                        </Button>
                    </div>
                    {missing ? <FieldError>{t.pathMissing}</FieldError> : null}
                </Field>
            </form>
        </>
    );
}

/** The references of one folder, each composition by its name, its template and its commit time. */
function References({
    ehrId,
    folder,
    unnamed,
    archived,
}: Readonly<{ ehrId: string; folder: FolderRow; unnamed: Failure | null; archived: boolean }>) {
    const { directory: t, record: words } = useViewerMessages();
    const locale = useLocale();
    const { moment, number } = useFormat();
    const count = folder.references.length;
    return (
        <Card className="min-w-0">
            <CardHeader className="flex flex-row items-center justify-between gap-2">
                <CardTitle>{folder.name}</CardTitle>
                <span className="text-muted-foreground text-sm">
                    {counted(locale, count, t.references, number(count))}
                </span>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
                {unnamed ? <p className="text-muted-foreground text-sm">{t.unnamed}</p> : null}
                {count === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.noReferences}</p>
                ) : (
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.composition}</TableHead>
                                <TableHead phone="under">{t.template}</TableHead>
                                <TableHead phone="under">{t.committed}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {folder.references.map((reference, index) => (
                                <TableRow key={`${reference.object ?? ''} ${index}`}>
                                    <TableCell
                                        className="font-medium"
                                        under={[
                                            ...(reference.template
                                                ? [{ label: t.template, value: <KeyText text={reference.template} /> }]
                                                : []),
                                            ...(reference.committed
                                                ? [{ label: t.committed, value: moment(reference.committed) }]
                                                : []),
                                        ]}
                                    >
                                        {reference.version ? (
                                            <span className="flex flex-col items-start gap-1">
                                                <Link
                                                    href={compositionHref(ehrId, reference.version)}
                                                    className="underline underline-offset-4"
                                                >
                                                    {reference.name}
                                                </Link>
                                                <DraftNote draft={reference.draft} />
                                            </span>
                                        ) : (
                                            <span className="text-muted-foreground font-normal">
                                                {unnamed ? null : `${archived ? words.archivedName : t.unknown} `}
                                                <code className="font-mono">{reference.object}</code>
                                            </span>
                                        )}
                                    </TableCell>
                                    <TableCell phone="under" className="font-mono">
                                        {reference.template ? <KeyText text={reference.template} /> : null}
                                    </TableCell>
                                    <TableCell phone="under" oneLine>
                                        {reference.committed ? moment(reference.committed) : ''}
                                    </TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                )}
            </CardContent>
        </Card>
    );
}

/** The directory's versions, newest first, each older one with Restore. */
function Versions({ ehrId, revisions }: Readonly<{ ehrId: string; revisions: Revision[] }>) {
    const t = useViewerMessages().directory;
    const { moment } = useFormat();
    const [all, setAll] = useState(false);
    const [restoring, setRestoring] = useState<Revision | null>(null);
    const [processing, setProcessing] = useState(false);
    const [errors, setErrors] = useState<Partial<Record<string, string>>>({});
    const committerOf = useCommitter();
    const current = revisions[0];
    const shown = all ? revisions : revisions.slice(0, FIRST_VERSIONS);
    const restore = () => {
        if (!current || !restoring) return;
        router.post(
            `${recordHref(ehrId, 'directory')}/restore`,
            { version: current.uid, restore: restoring.uid },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onError: setErrors,
                onSuccess: () => setErrors({}),
                onFinish: () => {
                    setProcessing(false);
                    setRestoring(null);
                },
            },
        );
    };
    return (
        <Card className="min-w-0">
            <CardHeader className="flex flex-row items-center justify-between gap-2">
                <CardTitle>{t.versions}</CardTitle>
                {!all && revisions.length > FIRST_VERSIONS ? (
                    <Button variant="outline" size="sm" onClick={() => setAll(true)}>
                        {t.showOlder}
                    </Button>
                ) : null}
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
                <RefusalAlert code={errors.cdr} />
                {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.versionHead}</TableHead>
                            <TableHead phone="under">{t.committed}</TableHead>
                            <TableHead phone="under">{t.committer}</TableHead>
                            <TableHead>
                                <span className="sr-only">{t.actions}</span>
                            </TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {shown.map((revision) => (
                            <TableRow key={revision.uid}>
                                <TableCell
                                    oneLine
                                    className="font-medium tabular-nums"
                                    under={[
                                        {
                                            label: t.committed,
                                            value: revision.commit ? moment(revision.commit.committed) : '',
                                        },
                                        {
                                            label: t.committer,
                                            value: revision.commit ? committerOf(revision.commit) : '',
                                        },
                                    ]}
                                >
                                    {revision === current ? (
                                        <>
                                            v{revision.number} {t.currentMark}
                                        </>
                                    ) : (
                                        <Link
                                            href={`${recordHref(ehrId, 'directory')}?version=${encodeURIComponent(revision.uid)}`}
                                            className="underline underline-offset-4"
                                        >
                                            v{revision.number}
                                        </Link>
                                    )}
                                </TableCell>
                                <TableCell phone="under" oneLine>
                                    {revision.commit ? moment(revision.commit.committed) : ''}
                                </TableCell>
                                <TableCell phone="under">
                                    {revision.commit ? committerOf(revision.commit) : ''}
                                </TableCell>
                                <TableCell oneLine className="text-right">
                                    {revision === current || revision.commit?.change === 'deleted' ? null : (
                                        <Button variant="outline" size="sm" onClick={() => setRestoring(revision)}>
                                            {t.restore}
                                        </Button>
                                    )}
                                </TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            </CardContent>
            <ConfirmDialog
                open={restoring !== null}
                onOpenChange={(open) => {
                    if (!open) setRestoring(null);
                }}
                title={fill(t.restoreTitle, { number: restoring?.number ?? '' })}
                description={t.restoreLine}
                confirmLabel={t.restoreConfirm}
                onConfirm={restore}
                processing={processing}
            />
        </Card>
    );
}

/**
 * A record's directory: the folder tree with each folder's count, one folder's references and the
 * directory's versions. An address names a folder by its position, never by its name.
 */
export default function RecordDirectory(props: Readonly<Props>) {
    const { ehrId, record, directory, unnamed, folder, older, revisions, now } = props;
    const t = useViewerMessages().directory;
    const view = directory.state === 'read' ? directory.value : null;
    const selected = view?.folders.find((row) => row.key === folder) ?? view?.folders[0];
    const base = recordHref(ehrId, 'directory');
    const hrefOf = (key: string) => {
        const query = new URLSearchParams();
        if (key !== '') query.set('folder', key);
        if (older && view?.version) query.set('version', view.version);
        const text = query.toString();
        return text === '' ? base : `${base}?${text}`;
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="directory"
                    now={now}
                    primary={
                        view && !older ? (
                            <Link
                                href={`${base}/edit`}
                                className={buttonVariants({
                                    variant: archivedSince(record) === null ? 'default' : 'outline',
                                })}
                            >
                                {t.edit}
                            </Link>
                        ) : undefined
                    }
                />
                {older ? (
                    <p className="text-sm">
                        {t.olderLine}{' '}
                        <Link href={base} className="underline underline-offset-4">
                            {t.current}
                        </Link>
                    </p>
                ) : null}
                <div className="grid items-start gap-6 lg:grid-cols-[20rem_minmax(0,1fr)]">
                    <section className="flex min-w-0 flex-col gap-3">
                        <div className="flex items-center justify-between gap-2">
                            <h2 className="font-semibold">{t.folders}</h2>
                            {view?.number ? (
                                <span className="text-muted-foreground text-sm">
                                    {fill(t.version, { number: view.number })}
                                </span>
                            ) : null}
                        </div>
                        {directory.state === 'failed' ? (
                            <FailureNote failure={directory.failure} />
                        ) : view && selected ? (
                            <Folders
                                key={`${view.version ?? ''} ${selected.key}`}
                                folders={view.folders}
                                selected={selected.key}
                                hrefOf={hrefOf}
                            />
                        ) : (
                            <p className="text-muted-foreground text-sm">{t.none}</p>
                        )}
                    </section>
                    <section className="flex min-w-0 flex-col gap-6">
                        {selected ? (
                            <References
                                ehrId={ehrId}
                                folder={selected}
                                unnamed={unnamed}
                                archived={archivedSince(record) !== null}
                            />
                        ) : null}
                        {revisions.state === 'failed' ? (
                            <FailureNote failure={revisions.failure} />
                        ) : revisions.value.length > 0 ? (
                            <Versions ehrId={ehrId} revisions={revisions.value} />
                        ) : null}
                    </section>
                </div>
            </div>
        </>
    );
}

RecordDirectory.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'directory' },
    ],
});
