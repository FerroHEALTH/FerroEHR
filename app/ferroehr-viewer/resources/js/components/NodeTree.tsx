// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ChevronDownIcon, ChevronRightIcon } from 'lucide-react';
import { type KeyboardEvent, useRef, useState } from 'react';

/** One node of a tree, in tree order. */
export type TreeNode = {
    /** What tells it from every other node. */
    key: string;
    /** How deep it lies, the root at `0`. */
    depth: number;
    name: string;
    /** Its code, drawn before the name. */
    code?: string;
    /** Its type, drawn after the name. */
    type: string;
    /** Its occurrences, drawn last. */
    occurrences?: string;
};

/** The index of the parent of the node at `index`, or `-1` at the root. */
function parentOf(nodes: readonly TreeNode[], index: number): number {
    const depth = nodes[index]?.depth ?? 0;
    return nodes.findLastIndex((node, at) => at < index && node.depth < depth);
}

/**
 * The nodes of a template or an archetype as a tree after the WAI-ARIA Authoring Practices' tree view: one tab stop,
 * Up, Down, Home and End to move the selection, Right to open a node or enter it, and Left to close
 * it or reach its parent. The chevron opens and closes a node with a click.
 */
export function NodeTree({
    nodes,
    label,
    selected,
    onSelect,
}: Readonly<{
    /** Every node in tree order. */
    nodes: readonly TreeNode[];
    label: string;
    selected: number;
    onSelect: (index: number) => void;
}>) {
    const tree = useRef<HTMLUListElement>(null);
    const [closed, setClosed] = useState<ReadonlySet<number>>(new Set());
    const branch = (index: number) => (nodes[index + 1]?.depth ?? 0) > (nodes[index]?.depth ?? 0);

    const visible: number[] = [];
    let hiddenBelow = Number.POSITIVE_INFINITY;
    for (const [index, node] of nodes.entries()) {
        if (node.depth > hiddenBelow) continue;
        visible.push(index);
        hiddenBelow = closed.has(index) ? node.depth : Number.POSITIVE_INFINITY;
    }

    const toggle = (index: number) => {
        const next = new Set(closed);
        if (!next.delete(index)) {
            next.add(index);
            // A selection the closed branch hides moves to the branch itself.
            const end = nodes.findIndex((node, at) => at > index && node.depth <= (nodes[index]?.depth ?? 0));
            if (selected > index && (end === -1 || selected < end)) onSelect(index);
        }
        setClosed(next);
    };
    const move = (index: number | undefined) => {
        if (index === undefined || index < 0) return;
        onSelect(index);
        tree.current?.querySelector<HTMLElement>(`[data-node="${index}"]`)?.focus();
    };
    const keys = (event: KeyboardEvent) => {
        const at = visible.indexOf(selected);
        const actions: Partial<Record<string, () => void>> = {
            ArrowDown: () => move(visible[at + 1]),
            ArrowUp: () => move(visible[at - 1]),
            Home: () => move(visible[0]),
            End: () => move(visible.at(-1)),
            ArrowRight: () => {
                if (!branch(selected)) return;
                if (closed.has(selected)) toggle(selected);
                else move(selected + 1);
            },
            ArrowLeft: () => {
                if (branch(selected) && !closed.has(selected)) toggle(selected);
                else move(parentOf(nodes, selected));
            },
        };
        const action = actions[event.key];
        if (action === undefined) return;
        event.preventDefault();
        action();
    };

    return (
        <ul ref={tree} role="tree" aria-label={label} className="flex flex-col gap-px" onKeyDown={keys}>
            {visible.map((index) => {
                const node = nodes[index];
                if (!node) return null;
                const parent = branch(index);
                const Chevron = closed.has(index) ? ChevronRightIcon : ChevronDownIcon;
                return (
                    <li
                        key={node.key}
                        data-node={index}
                        role="treeitem"
                        aria-level={node.depth + 1}
                        aria-expanded={parent ? !closed.has(index) : undefined}
                        aria-selected={index === selected}
                        tabIndex={index === selected ? 0 : -1}
                        onClick={() => onSelect(index)}
                        // The indent stops growing at the sixth level, so a deep node keeps its name.
                        style={{ paddingLeft: `${10 + Math.min(node.depth, 5) * 22}px` }}
                        className="hover:bg-muted focus-visible:ring-ring/50 aria-selected:bg-accent flex h-9 cursor-pointer items-center gap-2 rounded-md pr-2.5 text-sm outline-none focus-visible:ring-[3px]"
                    >
                        <span
                            aria-hidden="true"
                            className="text-muted-foreground flex size-4 shrink-0 items-center"
                            onClick={
                                parent
                                    ? (event) => {
                                          event.stopPropagation();
                                          toggle(index);
                                      }
                                    : undefined
                            }
                        >
                            {parent ? <Chevron className="size-4" /> : null}
                        </span>
                        {node.code === undefined ? null : (
                            <span className="text-muted-foreground w-14 shrink-0 font-mono text-xs">{node.code}</span>
                        )}
                        <span className={parent ? 'truncate font-medium' : 'truncate'}>{node.name}</span>
                        <span className="text-muted-foreground ml-auto font-mono text-xs">{node.type}</span>
                        {node.occurrences === undefined ? null : (
                            <span className="text-muted-foreground w-11 shrink-0 text-right text-xs tabular-nums">
                                {node.occurrences}
                            </span>
                        )}
                    </li>
                );
            })}
        </ul>
    );
}
