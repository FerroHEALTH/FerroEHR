// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of adding a directive and of the summary before the settings are committed, in English. */
export const directive = {
    addLine: 'One instruction of the person about who may see their data. The CDR decides each request by it.',
    nameLine: 'Shown in this list only. The name decides nothing.',
    kindLines: {
        consent: 'A permission, or a refusal the caller is told about.',
        restriction: 'Hides data from health professionals. To them it reads as if it does not exist.',
        opt_out: 'Keeps the whole record out of the health data access services.',
        delegation: 'What a representative may do for this person.',
    } as Record<string, string>,
    denyLine: 'The caller is told that access is refused. To hide data without a trace, choose Restriction.',
    coversWords: {
        record: 'The whole record',
        documents: 'Documents of this record',
        kinds: 'Kinds of document',
        categories: 'Categories of data',
        sensitivities: 'Data the access policy marks',
    } as Record<string, string>,
    coversLines: {
        record: 'Also what is added later.',
        documents: 'Each document you choose, with its later versions.',
        kinds: 'Every document of the kinds you choose, also ones added later.',
        categories: 'Every document of the categories you choose, also ones added later.',
        sensitivities: 'Every document the access policy marks this way, also ones added later.',
    } as Record<string, string>,
    documents: 'Documents',
    kinds: 'Kinds of document',
    undated: 'No date',
    held: '{count} that this covers now',
    heldNone: 'None that this covers now',
    unmapped: 'The CDR puts no kind of document in this category, so it covers nothing.',
    noData: 'The CDR names no category of data.',
    filter: 'Filter the list',
    noMatch: 'Nothing matches.',
    noDocuments: 'The viewer found no document in this record.',
    noKinds: 'The viewer found no kind of document at the CDR.',
    storedFromDay: 'Only stored from',
    storedUntilDay: 'Only stored until',
    names: 'Whom it is about',
    namesNone: 'Nobody named: it is about everyone.',
    namesNoneRestriction: 'Nobody named: it hides the data from every health professional.',
    except: 'Except',
    exceptNone: 'Whom it leaves out, such as the GP. A permission beside a refusal does not do this: the refusal wins.',
    searchParty: 'Search by name or identifier',
    dropParty: 'Remove {name}',
    review: 'Check what changes',
    reviewLine: 'The new settings apply to the next request.',
    reviewNone: 'No directive changes, only names or their order.',
    care: 'Tell the person: hiding data can affect the care they get.',
    commit: 'Commit',
    theRecord: 'the whole record',
    theDocuments: 'these documents: {documents}',
    theChosen: {
        kinds: 'every document of these kinds: {chosen}',
        categories: 'every document of these categories: {chosen}',
        sensitivities: 'every document the access policy marks as: {chosen}',
    } as Record<string, string>,
    kindNow: '{kind} ({count} now)',
    storedFrom: ', stored from {from}',
    storedUntil: ', stored until {until}',
    professionals: 'Every health professional',
    representatives: 'Every representative',
    everyone: 'Everyone but the person',
    hides: '{who}: no longer sees {what}. It reads as if it does not exist.',
    refuses: '{who}: is refused {what}, and is told so.',
    permits:
        '{who}: may see {what} without a care relationship, as far as their role allows. This lifts no restriction or refusal.',
    delegationPermits: '{who}: may see {what} for this person, while the representation is recorded.',
    delegationDenies: '{who}: is refused {what} when acting for this person.',
    optOut: 'The health data access services no longer reach this record.',
    exceptLine: 'This does not apply to {who}.',
    coversNone: 'There is none that this covers now. It covers what is added later.',
    starts: 'It starts on {from}.',
    ends: 'It ends after {until}.',
    emergencyOpens:
        'In an emergency, a caller the access policy allows this, and who gives a reason, still sees it. The access log names them.',
    emergencyHolds: 'An emergency does not open it either.',
    removed: 'This directive no longer applies.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        directive: typeof directive;
    }
}
