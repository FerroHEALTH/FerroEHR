// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    Field,
    FieldDescription,
    FieldGroup,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { DownloadIcon, UploadIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { moveRepository, type LeftOut, type Progress } from '@/lib/repository';
import type { Part } from '@/types/view';

/** A dump or a load that ended: which of the two, where, and what the CDR left out. */
type Ended = { way: 'dump' | 'load'; location: string; answer: Part<LeftOut[]> };

/** The EHRs and parties `entities` with what the CDR says of each. */
function Entities({ entities, caption }: Readonly<{ entities: readonly LeftOut[]; caption: string }>) {
    const r = useViewerMessages().serverRepository;
    return (
        <Table>
            <TableCaption className="sr-only">{caption}</TableCaption>
            <TableHeader>
                <TableRow>
                    <TableHead>{r.entity}</TableHead>
                    <TableHead>{r.reason}</TableHead>
                </TableRow>
            </TableHeader>
            <TableBody>
                {entities.map((entity) => (
                    <TableRow key={`${entity.kind}-${entity.id}`}>
                        <TableCell className="sm:whitespace-nowrap">
                            {entity.kind} <code className="font-mono text-xs">{entity.id}</code>
                        </TableCell>
                        <TableCell>{entity.error ?? r.noReason}</TableCell>
                    </TableRow>
                ))}
            </TableBody>
        </Table>
    );
}

/**
 * How the last dump or load ended: the CDR's refusal, an outcome nobody knows with what to do then,
 * everything taken, or each entity left out or loaded without a party it names.
 */
function Outcome({ ended }: Readonly<{ ended: Ended }>) {
    const r = useViewerMessages().serverRepository;
    if (ended.answer.state === 'failed') {
        const { failure } = ended.answer;
        const meaning = failure.status === null ? r.unknown[ended.way] : r.refusals[`${ended.way}-${failure.status}`];
        return (
            <div className="flex flex-col gap-2">
                <FailureNote failure={failure} />
                {meaning ? <p className="text-sm">{meaning}</p> : null}
            </div>
        );
    }
    const leftOut = ended.answer.value.filter((entity) => !entity.taken);
    const incomplete = ended.answer.value.filter((entity) => entity.taken && entity.error !== null);
    if (leftOut.length === 0 && incomplete.length === 0) {
        return <p className="text-sm">{fill(ended.way === 'dump' ? r.dumped : r.loaded, { at: ended.location })}</p>;
    }
    return (
        <div className="flex flex-col gap-2">
            {leftOut.length > 0 ? (
                <>
                    <p className="text-sm">{fill(r.leftOut, { count: leftOut.length })}</p>
                    <Entities entities={leftOut} caption={r.leftOutCaption} />
                </>
            ) : null}
            {incomplete.length > 0 ? (
                <>
                    <p className="text-sm">{fill(r.incomplete, { count: incomplete.length })}</p>
                    <Entities entities={incomplete} caption={r.incompleteCaption} />
                </>
            ) : null}
        </div>
    );
}

/** How far the CDR is with a dump or a load, which it says every two seconds. */
function AtWork({ progress }: Readonly<{ progress: Progress | null }>) {
    const r = useViewerMessages().serverRepository;
    const { number } = useFormat();
    if (progress === null) return <p className="text-sm">{r.starting}</p>;
    const { ehrs, ehrsTotal, parties } = progress;
    const values = { ehrs: number(ehrs), total: number(ehrsTotal ?? 0), parties: number(parties) };
    return <p className="text-sm tabular-nums">{fill(ehrsTotal === null ? r.atWork : r.atWorkOf, values)}</p>;
}

/** The dump of the repository to, and its load from, an archive on the CDR's own file system. */
export function RepositoryArchive() {
    const r = useViewerMessages().serverRepository;
    const [asking, setAsking] = useState<'dump' | 'load' | null>(null);
    const [location, setLocation] = useState('');
    const [format, setFormat] = useState('openehr_canonical_json');
    const [compression, setCompression] = useState('');
    const [running, setRunning] = useState(false);
    const [progress, setProgress] = useState<Progress | null>(null);
    const [ended, setEnded] = useState<Ended | null>(null);
    const at = location.trim();
    const start = async () => {
        if (asking === null || at === '') return;
        const way = asking;
        setRunning(true);
        setProgress(null);
        setEnded(null);
        const answer = await moveRepository(
            way,
            way === 'dump'
                ? { location: at, format, ...(compression === '' ? {} : { compression }) }
                : { location: at },
            setProgress,
        );
        setRunning(false);
        setAsking(null);
        setEnded({ way, location: at, answer });
    };
    const choice = (
        id: string,
        label: string,
        items: readonly { value: string; label: string }[],
        [value, set]: readonly [string, (value: string) => void],
    ) => (
        <Field>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Select items={items} value={value} onValueChange={(picked) => set(String(picked ?? ''))}>
                <SelectTrigger id={id} className="w-full data-placeholder:text-foreground">
                    <SelectValue />
                </SelectTrigger>
                <SelectContent>
                    {items.map((item) => (
                        <SelectItem key={item.value} value={item.value}>
                            {item.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
        </Field>
    );
    return (
        <Card>
            <CardHeader>
                <CardTitle>{r.archive}</CardTitle>
                <CardDescription>{r.archiveLine}</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                <div className="flex flex-wrap gap-2">
                    <Button variant="outline" onClick={() => setAsking('dump')}>
                        <DownloadIcon aria-hidden="true" />
                        {r.dump}
                    </Button>
                    <Button variant="outline" onClick={() => setAsking('load')}>
                        <UploadIcon aria-hidden="true" />
                        {r.load}
                    </Button>
                </div>
                <div aria-live="polite">{ended ? <Outcome ended={ended} /> : null}</div>
            </CardContent>
            <ConfirmDialog
                open={asking !== null}
                onOpenChange={(open) => !open && !running && setAsking(null)}
                title={asking === 'load' ? r.loadTitle : r.dumpTitle}
                description={asking === 'load' ? r.loadLine : r.dumpLine}
                confirmLabel={asking === 'load' ? r.loadConfirm : r.dumpConfirm}
                onConfirm={() => void start()}
                processing={running}
            >
                <FieldGroup>
                    <Field>
                        <FieldLabel htmlFor="archive-location">{r.location}</FieldLabel>
                        <Input
                            id="archive-location"
                            value={location}
                            onChange={(event) => setLocation(event.target.value)}
                            className="font-mono"
                            autoComplete="off"
                            spellCheck={false}
                            required
                        />
                        <FieldDescription>{r.locationLine}</FieldDescription>
                    </Field>
                    {asking === 'load' ? null : (
                        <>
                            {choice(
                                'archive-format',
                                r.format,
                                [
                                    { value: 'openehr_canonical_json', label: 'JSON' },
                                    { value: 'openehr_canonical_xml', label: 'XML' },
                                ],
                                [format, setFormat],
                            )}
                            {choice(
                                'archive-compression',
                                r.compression,
                                [
                                    { value: '', label: r.loose },
                                    { value: 'zip', label: 'ZIP' },
                                    { value: '7z', label: '7z' },
                                ],
                                [compression, setCompression],
                            )}
                        </>
                    )}
                    <div className="flex flex-col gap-2 text-sm">
                        <p>{r.archiveStays}</p>
                        <p className="text-muted-foreground">{r.archiveRole}</p>
                    </div>
                </FieldGroup>
                {running ? (
                    <div role="status">
                        <AtWork progress={progress} />
                    </div>
                ) : null}
            </ConfirmDialog>
        </Card>
    );
}
