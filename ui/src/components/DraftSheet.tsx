import { useEffect, useMemo, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { writeClipboard } from "../native";
import { DRAFT, type DraftField, FOLD_LINES, parseDraft } from "../messageObjects";
import { fence } from "./CodeSheet";
import { CopyKey, Sheet } from "./Sheet";

/** A count and its noun: 1 word, 168 words. */
const count = (n: number, noun: string) => `${n.toLocaleString("en-US")} ${n === 1 ? noun : `${noun}s`}`;

/**
 * Text the person will copy out, on one sheet in the bubble: the head says it
 * is a draft, what kind and how long, with Copy standing on it; the header
 * fields (To, Subject) sit over a hairline, each a press to copy its value;
 * the body is at reading size on a measure that does not stretch with the
 * window. A draft is the one object that holds long text, and it is never
 * split or paced: past about sixteen lines it folds, as a long table does,
 * and opens whole. Copy always takes the whole body as plain text.
 */
export function DraftSheet({ source, caption }: { source: string; caption?: string | undefined }) {
	const draft = useMemo(() => parseDraft(source), [source]);
	const words = count(draft.words, "word");
	const paragraphs = count(draft.paragraphs, "paragraph");
	const tall = draft.lines > FOLD_LINES;
	return (
		<Sheet
			kind="draft"
			name={["Draft", draft.kind, words].filter(Boolean).join(", ")}
			label={
				<>
					<b>Draft</b>
					{draft.kind !== undefined && ` · ${draft.kind}`} · {words}
				</>
			}
			keys={null}
			standing={<CopyKey text={draft.plain} title="Copy the draft as plain text" />}
			openKey
			copy={{ text: draft.plain, title: "Copy the draft as plain text" }}
			open={{ kind: "draft", text: fence(source, DRAFT, undefined), fact: ["Draft", draft.kind, words, paragraphs].filter(Boolean).join(" · "), caption, copy: draft.plain }}
			cut={tall ? { summary: `${words} · ${paragraphs}`, wide: false, tall: true, lead: "Show all" } : null}
		>
			{draft.fields.length > 0 && (
				<dl className="draft-fields">
					{draft.fields.map((field, index) => (
						// biome-ignore lint/suspicious/noArrayIndexKey: a field is its place in the header; two may share a name.
						<Field key={index} field={field} />
					))}
				</dl>
			)}
			{draft.body !== "" && (
				<div className="draft-body">
					<ReactMarkdown remarkPlugins={[remarkGfm]} components={BODY} allowedElements={ALLOWED} unwrapDisallowed skipHtml>
						{draft.body}
					</ReactMarkdown>
				</div>
			)}
		</Sheet>
	);
}

/** A header field: its name in the instrument face, and its value, which a press copies. Its name says Copied for a moment. */
function Field({ field }: { field: DraftField }) {
	const [copied, setCopied] = useState(false);
	useEffect(() => {
		if (!copied) return;
		const timer = window.setTimeout(() => setCopied(false), 1500);
		return () => window.clearTimeout(timer);
	}, [copied]);
	return (
		<div className="draft-field" data-subject={field.name.toLowerCase() === "subject" || undefined}>
			<dt>{copied ? "Copied" : field.name}</dt>
			<dd>
				<button
					type="button"
					className="draft-value"
					title={`Copy ${field.name.toLowerCase()}`}
					onClick={(event) => {
						// The value's own press, not the sheet's, which opens a folded draft.
						event.stopPropagation();
						void writeClipboard(field.value).then(() => setCopied(true));
					}}
				>
					{field.value}
				</button>
			</dd>
		</div>
	);
}

/** What a draft's body may hold: paragraphs, emphasis, lists and headings. Anything else is its words. */
const ALLOWED = ["p", "br", "strong", "em", "del", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6", "a", "code", "img"];

const heading: Components["h1"] = ({ children }) => <p className="md-heading">{children}</p>;

const BODY: Components = {
	h1: heading,
	h2: heading,
	h3: heading,
	h4: heading,
	h5: heading,
	h6: heading,
	/* A draft is copied and sent, not browsed: a link is its words and its
	 * address, as Copy writes it, and opens nothing here. */
	a: ({ children, href }) => (
		<>
			{children}
			{href !== undefined && typeof children === "string" && children !== href && `mailto:${children}` !== href ? ` (${href})` : null}
		</>
	),
	/* Code in a draft is its characters; the email it becomes has no chips. */
	code: ({ children }) => <>{children}</>,
	/* A picture is its words, as Copy writes it; nothing is fetched. */
	img: ({ alt }) => <>{alt}</>,
};
