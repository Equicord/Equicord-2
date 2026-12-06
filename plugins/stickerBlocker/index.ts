const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    showGif: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a snazzy cat gif",
        default: true,
    },
    showMessage: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a message detailing which id was blocked",
        default: false,
    },
    showButton: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a button to unblock the gif",
        default: true,
    },
    blockedStickers: {
        type: OptionType.STRING,
        description: "The list of blocked sticker IDs (don't edit unless you know what you're doing)",
        default: "",
    },
});

function parseBlockedIds(): Set<string> {
    const out = new Set<string>();
    for (const part of settings.store.blockedStickers.split(",")) {
        const id = part.trim();
        if (id) out.add(id);
    }
    return out;
}

function scrubStickers(msg: Record<string, any>): boolean {
    if (!msg || typeof msg !== "object") return false;
    const blocked = parseBlockedIds();
    if (blocked.size === 0) return false;

    const removed: { id: string; name?: string }[] = [];
    let changed = false;

    if (Array.isArray(msg.sticker_items) && msg.sticker_items.length > 0) {
        const kept = [];
        for (const s of msg.sticker_items) {
            if (s && typeof s.id === "string" && blocked.has(s.id)) {
                removed.push({ id: s.id, name: s.name });
                changed = true;
            } else {
                kept.push(s);
            }
        }
        if (changed) msg.sticker_items = kept;
    }

    if (Array.isArray(msg.stickers) && msg.stickers.length > 0) {
        const before = msg.stickers.length;
        msg.stickers = msg.stickers.filter((s: any) => !(s && typeof s.id === "string" && blocked.has(s.id)));
        if (msg.stickers.length !== before) changed = true;
    }

    if (changed && settings.store.showMessage && removed.length > 0) {
        const notices = removed.map(s => `Blocked Sticker. ID: ${s.id}, NAME: ${s.name ?? "Unknown"}`);
        const prefix = typeof msg.content === "string" && msg.content.length > 0 ? `${msg.content}\n` : "";
        msg.content = `${prefix}${notices.join("\n")}`;
    }

    return changed;
}

definePlugin({
    name: "StickerBlocker",
    description: "Allows you to block stickers from being displayed.",
    authors: [{ name: "Samwich", id: "976176454511509554" }],
    tags: ["Chat", "Emotes", "Utility"],
    settings,

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
    },
});
