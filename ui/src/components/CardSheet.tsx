import type { ReactNode } from "react";
import { type Card, type CardBlock, cardTable, type Figure, lacks, lineWords } from "../messageObjects";
import { Sheet } from "./Sheet";

/**
 * An object read at a glance, on one sheet in the bubble: its label and
 * detail on the head, then the blocks the teammate chose, in its order and
 * drawn by the window, so every card looks like Hotline. Every string is
 * drawn as text: nothing in a card is markup, and nothing in it is a link.
 * A badge stands at the top right of the body. Figures, rows and columns go
 * to the bubble's Copy as tab-separated lines.
 */
export function CardSheet({ card }: { card: Card }) {
	const head = card.label !== undefined || card.detail !== undefined;
	const badge = card.blocks.find((block) => block.type === "badge");
	const table = cardTable(card);
	return (
		<Sheet
			kind="card"
			name={[card.label, card.detail].filter(Boolean).join(", ") || "Card"}
			label={
				head ? (
					<>
						{card.label !== undefined && <b>{card.label}</b>}
						{card.label !== undefined && card.detail !== undefined && " · "}
						{card.detail}
					</>
				) : undefined
			}
			keys={null}
			{...(table !== undefined ? { copy: { text: table, title: "Copy the figures" } } : {})}
		>
			<div className="card-body">
				{badge !== undefined && <Block block={badge} />}
				{card.blocks.map((block, index) =>
					block.type === "badge" ? null : (
						// biome-ignore lint/suspicious/noArrayIndexKey: a block is its place in the card.
						<Block key={index} block={block} />
					),
				)}
			</div>
		</Sheet>
	);
}

function Block({ block }: { block: CardBlock }): ReactNode {
	switch (block.type) {
		case "title":
			return <div className="card-title">{block.text}</div>;
		case "text":
			return <div className="card-text">{block.text}</div>;
		case "badge":
			return (
				<div className="card-badge" data-tone={block.tone}>
					{block.text}
					{block.sub !== undefined && <small> {block.sub}</small>}
				</div>
			);
		case "figure":
			return (
				<div className="card-figure">
					<Value value={block.value} unit={block.unit} />
					{block.label !== undefined && <span className="card-figure-label"> {block.label}</span>}
				</div>
			);
		case "figures":
			return (
				<ul className="card-figures" data-count={block.items.length}>
					{block.items.map((item, index) => (
						// biome-ignore lint/suspicious/noArrayIndexKey: a figure is its place in the row.
						<FigureItem key={index} item={item} />
					))}
				</ul>
			);
		case "progress": {
			const share = Math.round(block.value * 100);
			const said = [block.left, block.right].filter(Boolean).join(", ");
			return (
				<div className="card-progress">
					{/* biome-ignore lint/a11y/useSemanticElements: a <meter> is drawn by the platform, each its own way; this one is drawn in the window's tokens and says the same to a screen reader. */}
					<div className="card-meter" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share} aria-valuetext={said || `${share}%`}>
						<span style={{ width: `${share}%` }} />
					</div>
					{(block.left !== undefined || block.right !== undefined) && (
						<div className="card-ends" aria-hidden="true">
							<span>{block.left}</span>
							<span>{block.right}</span>
						</div>
					)}
				</div>
			);
		}
		case "rows":
			return (
				<ul className="card-rows">
					{block.items.map((row, index) => (
						// biome-ignore lint/suspicious/noArrayIndexKey: a row is its place in the list.
						<li key={index} className="card-row">
							<span className="card-row-title">
								{row.title}
								{row.note !== undefined && <span className="card-row-note"> {row.note}</span>}
							</span>
							{row.value !== undefined && <span className="card-row-value">{row.value}</span>}
						</li>
					))}
				</ul>
			);
		case "columns":
			return (
				<ul className="card-columns" data-count={block.items.length}>
					{block.items.map((column, index) => (
						// biome-ignore lint/suspicious/noArrayIndexKey: a column is its place in the row.
						<li key={index} className="card-column" data-pick={column.pick || undefined}>
							<div className="card-column-name">
								<span>{column.name}</span>
								{column.pick && <span className="card-column-pick"> Pick</span>}
							</div>
							<div className="card-column-value">
								<Value value={column.value} unit={column.unit} />
							</div>
							{column.lines.length > 0 && (
								<ul className="card-column-lines">
									{column.lines.map((line, at) => (
										// biome-ignore lint/suspicious/noArrayIndexKey: a line is its place in the column.
										<li key={at} data-lacks={lacks(line) || undefined}>
											{lineWords(line)}
										</li>
									))}
								</ul>
							)}
						</li>
					))}
				</ul>
			);
	}
}

/** A figure in a row: the value and its unit, a plain label, and at most one change line. Read in that order: "4,700 tests passed". */
function FigureItem({ item }: { item: Figure }) {
	return (
		<li className="card-figure-item">
			<Value value={item.value} unit={item.unit} />
			<span className="card-figure-label"> {item.label}</span>
			{item.change !== undefined && (
				<span className="card-change" data-tone={item.tone}>
					{" "}
					{item.change}
				</span>
			)}
		</li>
	);
}

/** A value at the figure's size and its unit small after it, a space between for a screen reader. */
function Value({ value, unit }: { value: string; unit: string | undefined }) {
	return (
		<span className="card-value">
			{value}
			{unit !== undefined && <small> {unit}</small>}
		</span>
	);
}
