const { OptionType, definePlugin, definePluginSettings, native, stores } = equicord;

const settings = definePluginSettings({
    regex: {
        type: OptionType.STRING,
        description: "Regex to trigger on",
        default: "hop on (?:fortnite|fn)",
    },
    url: {
        type: OptionType.STRING,
        description: "URL to open",
        default: "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true",
    },
});

let selfId: string | null = null;

function isBlockedUser(userId?: string): boolean {
    if (!userId) return false;
    const rel = stores.relationship(userId);
    if (rel && Number(rel.type) === 2) return true;
    return stores.blocked().some(r => String(r?.id ?? r?.user?.id ?? "") === userId);
}

definePlugin({
    name: "HopOn",
    description: "Hop on! Opens a configurable URL when a message matches a custom regex in the current channel.",
    authors: [{ name: "lillith <3", id: "799319081723232267" }],
    tags: ["Fun"],
    settings,

    start() {
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
    },

    stop() {
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string; }; }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        MESSAGE_CREATE(msg: { author?: { id?: string; bot?: boolean; }; content?: string; }) {
            if (!msg?.content || typeof msg.content !== "string") return;
            const authorId = msg.author?.id ? String(msg.author.id) : "";
            const myId = selfId || (stores.me()?.id ? String(stores.me()?.id) : "");
            if (msg.author?.bot || (myId && authorId === myId)) return;
            if (isBlockedUser(authorId)) return;

            const pattern = settings.store.regex.trim();
            const targetUrl = settings.store.url.trim();
            if (!pattern || !targetUrl) return;
            try {
                if (new RegExp(pattern, "i").test(msg.content)) {
                    native.openExternal?.(targetUrl);
                }
            } catch {
                // Invalid user regex.
            }
        },
    },
});
