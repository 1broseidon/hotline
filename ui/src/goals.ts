/*
 * The goals a new teammate can start from: the plus's chips and the setup
 * wizard's Helps with, and the one the first teammate is made with, which
 * its first conversation's opener knows (Starters.tsx).
 */

/**
 * The goal the first teammate is offered. A person who has never written a
 * goal for an agent should not have to start from a blank line; one who has
 * will replace it.
 */
export const FIRST_GOAL = "Help me with whatever I bring you. Ask when something is unclear, and say what you did when you are done.";

/** Goals to start from, for a person who has not written one for an agent before. Each is a whole job, in plain words. */
export const GOALS: { label: string; goal: string }[] = [
	{ label: "Anything", goal: FIRST_GOAL },
	{
		label: "Code",
		goal: "Build and fix code in this folder. Run the tests before saying something works, and explain what you changed.",
	},
	{
		label: "Research",
		goal: "Research what I ask about. Find good sources, compare them, and give me a short answer with links.",
	},
	{
		label: "Writing",
		goal: "Help me write and edit. Keep my voice, make it clear and short, and suggest what to cut.",
	},
];
