import * as React from 'react';
import { GripVerticalIcon } from 'lucide-react';
import { LayoutGroup, Reorder, motion, useDragControls } from 'motion/react';
import { Checkbox } from '$lib/components/ui/checkbox';
import { cn } from '$lib/utils';

export interface SortableListItemData {
	id: string;
	label: string;
	enabled: boolean;
	disabled?: boolean;
	hint?: string;
}

interface SortableListProps {
	items: SortableListItemData[];
	onReorder: (enabledIds: string[]) => void;
	onToggle: (id: string, enabled: boolean) => void;
	getToggleLabel: (label: string) => string;
	className?: string;
}

export function SortableList({
	items,
	onReorder,
	onToggle,
	getToggleLabel,
	className,
}: SortableListProps) {
	const enabledItems = React.useMemo(
		() => items.filter((item) => item.enabled),
		[items],
	);
	const inactiveItems = React.useMemo(
		() => items.filter((item) => !item.enabled),
		[items],
	);

	const handleReorder = (nextEnabled: SortableListItemData[]) => {
		onReorder(nextEnabled.map((item) => item.id));
	};

	return (
		<LayoutGroup>
			<div className={cn('space-y-2', className)} data-slot="sortable-list">
				{enabledItems.length > 0 && (
					<Reorder.Group
						axis="y"
						values={enabledItems}
						onReorder={handleReorder}
						className="space-y-1.5"
					>
						{enabledItems.map((item, index) => (
							<ActiveSortableRow
								key={item.id}
								item={item}
								order={index + 1}
								onToggle={onToggle}
								toggleLabel={getToggleLabel(item.label)}
							/>
						))}
					</Reorder.Group>
				)}

				{inactiveItems.length > 0 && (
					<div className="space-y-1.5" data-slot="sortable-list-inactive">
						{inactiveItems.map((item) => (
							<motion.div
								key={item.id}
								layout="position"
								className={cn(
									'flex items-center justify-between gap-3 rounded-lg border border-border/60 bg-background/40 px-3 py-2 transition-colors',
									item.disabled
										? 'cursor-not-allowed bg-muted/40 opacity-50'
										: 'hover:border-border hover:bg-muted/30',
								)}
							>
								<div className="flex min-w-0 items-center gap-2.5">
									<Checkbox
										checked={false}
										disabled={item.disabled}
										aria-label={getToggleLabel(item.label)}
										onCheckedChange={(checked) => onToggle(item.id, Boolean(checked))}
									/>
									<span className="truncate text-sm text-muted-foreground">
										{item.label}
									</span>
								</div>
								{item.hint && (
									<span className="shrink-0 text-xs text-muted-foreground">
										{item.hint}
									</span>
								)}
							</motion.div>
						))}
					</div>
				)}
			</div>
		</LayoutGroup>
	);
}

function ActiveSortableRow({
	item,
	order,
	onToggle,
	toggleLabel,
}: {
	item: SortableListItemData;
	order: number;
	onToggle: (id: string, enabled: boolean) => void;
	toggleLabel: string;
}) {
	const dragControls = useDragControls();

	const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
		const target = e.target as HTMLElement | null;
		if (target?.closest('button, input, [role="checkbox"]')) return;
		dragControls.start(e);
	};

	return (
		<Reorder.Item
			value={item}
			id={item.id}
			dragListener={false}
			dragControls={dragControls}
			layout="position"
			transition={{ type: 'spring', stiffness: 420, damping: 32 }}
			whileDrag={{ scale: 1.015 }}
			className="list-none"
		>
			<div
				onPointerDown={handlePointerDown}
				style={{ touchAction: 'none' }}
				className={cn(
					'flex cursor-grab items-center justify-between gap-3 rounded-lg border border-border bg-card px-3 py-2 shadow-2xs transition-colors',
					'hover:border-border/90 hover:bg-accent/40 active:cursor-grabbing',
				)}
			>
				<div className="flex min-w-0 items-center gap-2.5">
					<Checkbox
						checked={true}
						disabled={item.disabled}
						aria-label={toggleLabel}
						onCheckedChange={(checked) => onToggle(item.id, Boolean(checked))}
					/>
					<span
						data-testid={`fallback-order-${item.id}`}
						className="inline-flex size-5 shrink-0 items-center justify-center rounded-md bg-muted text-xs font-medium tabular-nums text-foreground"
					>
						{order}
					</span>
					<span className="truncate text-sm font-medium text-foreground">
						{item.label}
					</span>
					{item.hint && (
						<span className="truncate text-xs text-muted-foreground">
							{item.hint}
						</span>
					)}
				</div>
				<button
					type="button"
					aria-label={item.label}
					onPointerDown={(e) => {
						e.stopPropagation();
						dragControls.start(e);
					}}
					className="inline-flex shrink-0 cursor-grab items-center justify-center rounded p-1 text-muted-foreground transition-colors hover:text-foreground active:cursor-grabbing"
				>
					<GripVerticalIcon className="size-4" />
				</button>
			</div>
		</Reorder.Item>
	);
}
