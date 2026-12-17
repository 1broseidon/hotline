// The replies from the approved mock-up (mocks/cards/cards.html, 17 Dec 2026),
// written as a teammate writes them: a sentence, then a ```draft or a ```card.
// The badge card is the 14 Dec mock's (action-card/blocks.html).

const MARISOL_BODY = [
	"Hi Marisol,",
	"",
	"Thanks for sending the revised quote. Before we sign, I want to settle three things so there are no surprises in January.",
	"",
	"First, the start date. Your quote says the crew can begin the week of the 11th, but the permit office told me inspections are booked through the 15th. Can you hold the 18th for us and confirm it in writing?",
	"",
	"Second, the allowance for tile. The quote gives $2,400, and the tile we picked at the showroom comes to $3,150 with trim. I would rather raise the allowance now than handle it as a change order later.",
	"",
	"Third, payment. I am fine with 30% on signing. I would like the last 10% held until the final walkthrough, not paid on “substantial completion”.",
	"",
	"If those three work for you, send the updated contract and I will sign it the same day.",
	"",
	"Best,",
	"George",
].join("\n");

/** 1 and 2: an email, with its header, whole in the bubble. */
export const MARISOL = [
	"Here’s a draft to Marisol. It asks for the 18th, the higher tile allowance and the 10% holdback.",
	"",
	"```draft",
	"Kind: Email",
	"To: Marisol Vega",
	"Subject: Revised quote: three things before we sign",
	"",
	MARISOL_BODY,
	"```",
].join("\n");

export const MARISOL_PLAIN = MARISOL_BODY;

/** 3: release notes, long enough to fold. */
export const RELEASE_NOTES = [
	"Release notes for Beta 7, written for the changelog.",
	"",
	"```draft",
	"Kind: Release notes",
	"",
	"## New in Beta 7",
	"",
	"**A real certificate for a server on a public address.** The installer can now get a free Let’s Encrypt certificate for the server’s IP address or hostname, and certbot renews it. iPhone needs one to reach a server that is not on your own network.",
	"",
	"**Every installed agent is offered.** The phone’s server setup now lists each agent it finds on the server, including one that has never run.",
	"",
	"**Node.js is asked about at install.** Claude Code and Codex need it, so the installer offers to put it in place, and says plainly when it is already there and which version it found.",
	"",
	"**The installer says where you will be reached.** When the address a server listens on is a private one, the installer says that phones and other desks away from your network will not reach it, and at a terminal it takes a public IP address or a hostname in its place, keeping the port you chose.",
	"",
	"**Fewer surprises on a slow link.** A desk that was asleep when its phone dialled now ends its links cleanly before it answers again, so the other desk is only ever waiting, never told it can be dialled nowhere.",
	"",
	"**A remade computer starts clean.** When a teammate’s computer is made again, a request that was already on its way with the old computer’s key is refused, and nothing else from before is presented to the new one.",
	"",
	"**Archiving waits for the roster.** A teammate archived while the roster is still loading now leaves it as an event you can see, instead of seeming to have left already.",
	"",
	"**Smaller fixes.** The phone keeps working with desks one and two versions older. Link previews load on the desk and the phone alike. A failed check on one platform no longer hides the others’ results, and the release notes in Settings now say which build they are for.",
	"```",
].join("\n");

/** 4: quick stats, four figures in a row. */
export const CHECKS = [
	"Green here on the second run. The first run caught one real fault, which is fixed.",
	"",
	"```card",
	JSON.stringify({
		label: "Checks",
		detail: "Beta 7 candidate · today 13:12",
		blocks: [
			{
				type: "figures",
				items: [
					{ value: "4,700", label: "tests passed", change: "+9 since Beta 6", tone: "up" },
					{ value: "0", label: "failed", change: "1 on the first run" },
					{ value: "9", unit: "of 9", label: "fast checks", change: "2 min 41 s" },
					{ value: "89", label: "installer tests", change: "+32 today", tone: "up" },
				],
			},
		],
	}),
	"```",
].join("\n");

/** 5: one figure with its detail. */
export const DISK = [
	"This Mac is short on space again. Most of it is build caches I can clear.",
	"",
	"```card",
	JSON.stringify(
		{
			label: "Disk",
			detail: "Macintosh HD",
			blocks: [
				{ type: "figure", value: "14 GB", label: "free of 1.8 TB" },
				{ type: "progress", value: 0.99, left: "1.79 TB used", right: "99%" },
				{
					type: "rows",
					items: [
						{ title: "Desktop build cache", note: "safe to clear", value: "142 GB" },
						{ title: "Linux check volume", note: "safe to clear", value: "93 GB" },
						{ title: "Phone build", value: "3.1 GB" },
					],
				},
			],
		},
		null,
		2,
	),
	"```",
].join("\n");

/** 6: plans and prices, the middle one picked. */
export const PLANS = [
	"Three sizes that fit a Hotline server. The middle one is the first that runs two teammates’ computers at once.",
	"",
	"```card",
	JSON.stringify({
		label: "Plans",
		detail: "Oracle Ampere A1 · per month",
		blocks: [
			{
				type: "columns",
				items: [
					{ name: "Always Free", value: "$0", lines: ["4 cores · 24 GB", "200 GB disk", "1 teammate computer", "~No reserved IP guarantee"] },
					{ name: "8 cores", value: "$29", unit: "/ mo", pick: true, lines: ["8 cores · 48 GB", "200 GB disk", "2 teammate computers", "Reserved public IP"] },
					{ name: "16 cores", value: "$88", unit: "/ mo", lines: ["16 cores · 96 GB", "500 GB disk", "4 teammate computers", "Reserved public IP"] },
				],
			},
			{ type: "text", text: "Prices here are placeholders for the mock-up, not a quote." },
		],
	}),
	"```",
].join("\n");

/** The 14 Dec card: a title beside a badge, a figure, a sentence and a share. */
export const TUITION = [
	"The second half of tuition hasn’t posted yet.",
	"",
	"```card",
	JSON.stringify({
		label: "Payment due",
		detail: "Primrose",
		blocks: [
			{ type: "title", text: "Primrose tuition, December" },
			{ type: "badge", text: "Dec 15", sub: "tomorrow", tone: "warn" },
			{ type: "figure", value: "$664.50", label: "second half" },
			{ type: "text", text: "First half paid Dec 2. The second has not posted yet." },
			{ type: "progress", value: 0.5, left: "$664.50 paid", right: "$1,329 total" },
		],
	}),
	"```",
].join("\n");

/** Every example, by the mock's number, for rendering and for pictures. */
export const EXAMPLES = { MARISOL, RELEASE_NOTES, CHECKS, DISK, PLANS, TUITION } as const;
