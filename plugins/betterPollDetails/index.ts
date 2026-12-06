const { definePlugin } = equicord;

function enrichPoll(msg: Record<string, any>): boolean {
    const poll = msg?.poll;
    if (!poll || !Array.isArray(poll.answers) || !poll.results || !Array.isArray(poll.results.answer_counts)) {
        return false;
    }
    const counts = new Map<number, number>();
    let total = 0;
    for (const c of poll.results.answer_counts) {
        if (typeof c?.id === "number" && typeof c?.count === "number") {
            counts.set(c.id, c.count);
            total += c.count;
        }
    }
    if (total === 0) return false;

    let changed = false;
    for (const ans of poll.answers) {
        const text = ans?.poll_media?.text;
        if (typeof ans?.answer_id !== "number" || typeof text !== "string") continue;
        if (/\(\d+ votes?, \d+%\)$/.test(text)) continue;
        const n = counts.get(ans.answer_id) ?? 0;
        const pct = Math.round((n / total) * 100);
        ans.poll_media.text = `${text} (${n} ${n === 1 ? "vote" : "votes"}, ${pct}%)`;
        changed = true;
    }
    return changed;
}

definePlugin({
    name: "BetterPollDetails",
    description: "Shows poll percentages and vote counts before voting or expiration without disabling the ability to vote",
    authors: [{ name: "lethied", id: "892246841016590386" }],
    tags: ["Chat", "Utility"],

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (enrichPoll(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (enrichPoll(msg)) return msg;
        },
    },
});
