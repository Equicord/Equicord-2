const { OptionType, definePlugin, definePluginSettings, files, native } = equicord;

interface CachedMsg {
    id: string;
    author: string;
    authorId: string;
    content: string;
    timestamp: string;
}

const MAX_PER_CHANNEL = 200;
const channelHistory = new Map<string, CachedMsg[]>();
const friendsList = new Map<string, { id: string; username: string }>();

const settings = definePluginSettings({
    openFileAfterExport: {
        type: OptionType.BOOLEAN,
        description: "Open the exported file in the default file handler after export",
        default: true,
    },
    exportContacts: {
        type: OptionType.BOOLEAN,
        description: "Export a list of friends to your clipboard. Adds a new button to the menu bar for the friends tab.",
        default: false,
    },
});

definePlugin({
    name: "ExportMessages",
    description: "Allows you to export any message to a file",
    authors: [
        { name: "veygax", id: "1119938236245094521" },
        { name: "dat_insanity", id: "0" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    stop() {
        channelHistory.clear();
        friendsList.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number; user?: { username?: string } }[]; users?: { id?: string; username?: string }[] }) {
            friendsList.clear();
            const userNames = new Map<string, string>();
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (typeof u?.id === "string" && typeof u?.username === "string") userNames.set(u.id, u.username);
                }
            }
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 1 && typeof r.id === "string") {
                        friendsList.set(r.id, { id: r.id, username: r.user?.username ?? userNames.get(r.id) ?? r.id });
                    }
                }
            }
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            let list = channelHistory.get(msg.channel_id);
            if (!list) {
                list = [];
                channelHistory.set(msg.channel_id, list);
            }
            list.push({
                id: msg.id,
                author: msg.author?.global_name || msg.author?.username || "Unknown",
                authorId: String(msg.author?.id ?? ""),
                content: typeof msg.content === "string" ? msg.content : "",
                timestamp: typeof msg.timestamp === "string" ? msg.timestamp : new Date().toISOString(),
            });
            if (list.length > MAX_PER_CHANNEL) list.shift();
        },
    },

    onBeforeMessageSend(channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;

        if (/^\/exportcontacts$/i.test(raw)) {
            const payload = JSON.stringify([...friendsList.values()], null, 2);
            files
                .saveJson("discord-contacts.json", payload)
                .then(saved => {
                    if (saved) native.showToast?.(`Exported ${friendsList.size} contact(s).`);
                })
                .catch(() => {});
            return { cancel: true };
        }

        const m = raw.match(/^\/export(?:\s+(\d+))?$/i);
        if (!m) return;
        const limit = Math.max(1, Math.min(MAX_PER_CHANNEL, Number(m[1]) || 50));
        const list = (channelHistory.get(channelId) ?? []).slice(-limit);
        const payload = JSON.stringify(list, null, 2);
        files
            .saveJson(`channel-${channelId}-messages.json`, payload)
            .then(saved => {
                if (saved) native.showToast?.(`Exported ${list.length} message(s).`);
            })
            .catch(() => {});
        return { cancel: true };
    },
});
