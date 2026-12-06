const { definePlugin, dataStore, stores, messages, native } = equicord;

const STORE_KEY = "DraftNavigator_drafts";
let drafts: Record<string, string> = {};

definePlugin({
    name: "DraftNavigator",
    description: "Search unsent drafts, preview their text, and jump to the channel.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "rot", id: "1021210809164111932" }],

    async start() {
        const saved = await dataStore.get<Record<string, string>>(STORE_KEY);
        if (saved && typeof saved === "object") drafts = { ...saved };
    },

    commands: [
        {
            name: "draft",
            description: "Save, search, copy, or clear unsent channel drafts",
            usage: "/draft <save|list|clear> [text|query]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const rest = ctx.args.slice(1).join(" ").trim();
                if (sub === "save" && rest) {
                    drafts[ctx.channelId] = rest;
                    void dataStore.set(STORE_KEY, drafts);
                    messages.sendBotMessage(ctx.channelId, `Saved draft for <#${ctx.channelId}> (${rest.length} chars).`);
                } else if (sub === "clear") {
                    delete drafts[ctx.channelId];
                    void dataStore.set(STORE_KEY, drafts);
                    messages.sendBotMessage(ctx.channelId, `Cleared draft for <#${ctx.channelId}>.`);
                } else {
                    const q = sub === "list" ? rest.toLowerCase() : ctx.rawArgs.trim().toLowerCase();
                    const entries = Object.entries(drafts).filter(([cid, text]) => {
                        if (!q) return true;
                        const ch = stores.channel(cid);
                        return text.toLowerCase().includes(q) || String(ch?.name ?? cid).toLowerCase().includes(q);
                    });
                    if (!entries.length) {
                        messages.sendBotMessage(ctx.channelId, "No matching saved drafts.");
                        return { cancel: true };
                    }
                    const lines = entries.slice(0, 10).map(([cid, text]) => {
                        const ch = stores.channel(cid);
                        return `• #${ch?.name || cid}: ${text.slice(0, 60)}`;
                    });
                    native.copyToClipboard?.(entries[0][1]);
                    messages.sendBotMessage(ctx.channelId, `Saved drafts (${entries.length}):\n${lines.join("\n")}`);
                }
                return { cancel: true };
            },
        },
    ],
});
