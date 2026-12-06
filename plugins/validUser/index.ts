const { definePlugin, RestAPI, users } = equicord;

const MENTION_RE = /<@!?(\d{17,20})>/g;
const userCache = new Map<string, Record<string, any>>();
const inFlight = new Set<string>();

function fetchUser(id: string): void {
    if (userCache.has(id) || inFlight.has(id)) return;
    inFlight.add(id);
    RestAPI.get<Record<string, any>>({ url: `/users/${id}` })
        .then(res => {
            if (res.body && typeof res.body.id === "string") {
                if (userCache.size >= 1000) {
                    const oldest = userCache.keys().next().value;
                    if (oldest !== undefined) userCache.delete(oldest);
                }
                userCache.set(id, res.body);
            }
        })
        .catch(() => {})
        .finally(() => inFlight.delete(id));
}

function hydrateMentions(msg: Record<string, any>): boolean {
    if (typeof msg?.content !== "string" || !msg.content.includes("<@")) return false;
    const existing = new Set<string>();
    if (Array.isArray(msg.mentions)) {
        for (const u of msg.mentions) {
            if (typeof u?.id === "string") existing.add(u.id);
        }
    }
    let changed = false;
    MENTION_RE.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = MENTION_RE.exec(msg.content)) !== null) {
        const id = m[1];
        if (existing.has(id)) continue;
        const cached = userCache.get(id) ?? (users.get(id) as Record<string, any> | undefined);
        if (cached) {
            if (!Array.isArray(msg.mentions)) msg.mentions = [];
            msg.mentions.push(cached);
            existing.add(id);
            changed = true;
        } else {
            fetchUser(id);
        }
    }
    return changed;
}

definePlugin({
    name: "ValidUser",
    description: "Fix mentions for unknown users showing up as '@unknown-user' (hover over a mention to fix it)",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Dolfies", id: "852892297661906993" },
    ],
    tags: ["Chat", "Utility"],

    stop() {
        userCache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (msg?.author?.id) userCache.set(msg.author.id, msg.author);
            if (hydrateMentions(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (hydrateMentions(msg)) return msg;
        },
    },
});
