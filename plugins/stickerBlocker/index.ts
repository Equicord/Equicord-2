const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const BLOCKED_GIF_URL = "https://equicord.org/assets/plugins/stickerBlocker/blocked.gif";
const MAX_ACCESSORIES = 50;

const settings = definePluginSettings({
    showGif: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a snazzy cat gif",
        default: true,
        restartNeeded: true,
    },
    showMessage: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a message detailing which id was blocked",
        default: false,
        restartNeeded: true,
    },
    showButton: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a button to unblock the gif",
        default: true,
        restartNeeded: true,
    },
    blockedStickers: {
        type: OptionType.STRING,
        description: "The list of blocked sticker IDs (don't edit unless you know what you're doing)",
        default: "",
    },
});

const disposers: (() => void)[] = [];
const accessoryDisposers: (() => void)[] = [];

function parseBlockedIds(): Set<string> {
    const out = new Set<string>();
    for (const part of (settings.store.blockedStickers || "").split(",")) {
        const id = part.trim();
        if (id) out.add(id);
    }
    return out;
}

function toggleBlock(id: string): boolean {
    const ids = parseBlockedIds();
    const wasBlocked = ids.has(id);
    if (wasBlocked) ids.delete(id);
    else ids.add(id);
    settings.store.blockedStickers = [...ids].join(", ");
    return !wasBlocked;
}

function attachUnblockButtons(messageId: string, removed: { id: string; name?: string }[]) {
    if (!settings.store.showButton || !messageId || !removed.length) return;
    while (accessoryDisposers.length >= MAX_ACCESSORIES) {
        accessoryDisposers.shift()?.();
    }

    const buttons: Equicord.UiNode[] = removed.map(s => ({
        type: "button",
        id: `unblock-${s.id}`,
        label: settings.store.showMessage ? "Unblock" : `Unblock ${s.name ?? s.id}`,
        icon: "icons/StickerPlus.svg",
        variant: "danger",
        size: "small",
        action: `unblock:${s.id}`,
    }));

    const dispose = ui.messageAccessories.add(`sticker-blocker-${messageId}`, {
        icon: "icons/StickerMinus.svg",
        label: "Blocked Sticker",
        tooltip: "Unblock sticker",
        node: {
            type: "row",
            gap: 6,
            wrap: true,
            children: buttons,
        },
        onClick(ev) {
            const id = ev.action?.startsWith("unblock:") ? ev.action.slice("unblock:".length) : removed[0]?.id;
            if (!id) return;
            toggleBlock(id);
            native.showToast?.(`Unblocked sticker ${id}.`, "success");
            dispose();
        },
    }, messageId);
    accessoryDisposers.push(dispose);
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

    if (changed && removed.length > 0) {
        if (settings.store.showMessage) {
            const notices = removed.map(s => `Blocked Sticker. ID: ${s.id}, NAME: ${s.name ?? "Unknown"}`);
            const prefix = typeof msg.content === "string" && msg.content.length > 0 ? `${msg.content}\n` : "";
            msg.content = `${prefix}${notices.join("\n")}`;
        }
        if (settings.store.showGif) {
            if (!Array.isArray(msg.embeds)) msg.embeds = [];
            msg.embeds.push({
                type: "image",
                url: BLOCKED_GIF_URL,
                image: { url: BLOCKED_GIF_URL, width: 160, height: 160 },
            });
        }
        if (typeof msg.id === "string") {
            attachUnblockButtons(msg.id, removed);
        }
    }

    return changed;
}

definePlugin({
    name: "StickerBlocker",
    description: "Allows you to block stickers from being displayed.",
    authors: [{ name: "Samwich", id: "976176454511509554" }],
    tags: ["Chat", "Emotes", "Utility"],
    settings,

    start() {
        disposers.push(
            ui.contextMenus.add("message", {
                id: "add-sticker-block",
                icon: "icons/StickerMinus.svg",
                label: "Block / Unblock Sticker",
                onClick(ev) {
                    if (!ev.channelId || !ev.messageId) return;
                    const msg = stores.message(ev.channelId, ev.messageId);
                    const items: any[] = Array.isArray(msg?.sticker_items) ? msg.sticker_items : [];
                    const target = items.find(s => s?.id && s.format_type !== 3);
                    if (!target) {
                        native.showToast?.("No blockable sticker on this message.", "info");
                        return;
                    }
                    const nowBlocked = toggleBlock(String(target.id));
                    native.showToast?.(
                        `${nowBlocked ? "Blocked" : "Unblocked"} sticker ${target.name ?? target.id}.`,
                        nowBlocked ? "warning" : "success",
                    );
                },
            }),
            ui.contextMenus.add("expression-picker", {
                id: "add-sticker-block",
                icon: "icons/StickerMinus.svg",
                label: "Block / Unblock Sticker",
                onClick(ev) {
                    const id = ev.value || ev.target;
                    if (!id) return;
                    const nowBlocked = toggleBlock(id);
                    native.showToast?.(
                        `${nowBlocked ? "Blocked" : "Unblocked"} sticker ${id}.`,
                        nowBlocked ? "warning" : "success",
                    );
                },
            }),
        );
    },

    stop() {
        while (disposers.length) disposers.pop()?.();
        while (accessoryDisposers.length) accessoryDisposers.pop()?.();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
    },
});
