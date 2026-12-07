import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, native } = equicord;

const STORE_KEY = "FavoriteAnything_items";
let favorites: string[] = [];

const settings = definePluginSettings({
    localThumbnails: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Generate file thumbnails locally instead of using an external service (placeholder.nin0.dev). Not compatible with mobile. Toggling this option will not affect existing favorites.",
    },
});

let removePopover: (() => void) | null = null;

definePlugin({
    name: "FavoriteAnything",
    description: "Favorite any image, video, or file attachment",
    tags: ["Chat", "Media", "Utility"],
    authors: [
        { name: "Davri", id: "457579346282938368" },
        { name: "nin0dev", id: "1395533040914141235" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<string[]>(STORE_KEY);
        if (Array.isArray(saved)) favorites = saved.filter(x => typeof x === "string");
        removePopover = ui.messagePopover.add("favorite-anything", {
            icon: "icons/StarOutline.svg",
            tooltip: "Toggle Favorite Attachments",
            label: "Favorite Attachment",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const urls: string[] = [];
                if (Array.isArray(msg?.attachments)) {
                    for (const a of msg.attachments) {
                        const u = a?.url || a?.proxy_url;
                        if (typeof u === "string" && u) urls.push(u);
                    }
                }
                if (Array.isArray(msg?.embeds)) {
                    for (const e of msg.embeds) {
                        const u = e?.image?.url || e?.video?.url || e?.thumbnail?.url;
                        if (typeof u === "string" && u && !urls.includes(u)) urls.push(u);
                    }
                }
                if (urls.length > 0) {
                    const allSaved = urls.every(u => favorites.includes(u));
                    if (allSaved) {
                        favorites = favorites.filter(f => !urls.includes(f));
                        void dataStore.set(STORE_KEY, favorites);
                        native.showToast?.(`FavoriteAnything: removed ${urls.length} attachment(s) (${favorites.length} remaining)`, "info");
                    } else {
                        let added = 0;
                        for (const u of urls) {
                            if (!favorites.includes(u)) {
                                favorites.push(u);
                                added++;
                            }
                        }
                        void dataStore.set(STORE_KEY, favorites);
                        native.showToast?.(`FavoriteAnything: favorited ${added} attachment(s) (${favorites.length} total)`, "success");
                    }
                    return;
                }
                if (favorites.length) {
                    native.copyToClipboard?.(favorites.join("\n"));
                    ui.modals.alert(
                        `FavoriteAnything (${favorites.length} Saved)`,
                        `${favorites.slice(0, 12).join("\n")}\n\nCopied all favorite URLs to clipboard.`,
                    );
                } else {
                    native.showToast?.("FavoriteAnything: no attachments on this message (use /fav add <url>)", "info");
                }
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "fav",
            description: "Add, list, or remove favorited attachment URLs",
            usage: "/fav <add|remove|list> [url]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const url = (ctx.args[1] || "").trim();
                if (sub === "add" && url) {
                    if (!favorites.includes(url)) {
                        favorites.push(url);
                        void dataStore.set(STORE_KEY, favorites);
                    }
                    messages.sendBotMessage(ctx.channelId, `Favorited attachment (${favorites.length} total).`);
                } else if (sub === "remove" && url) {
                    favorites = favorites.filter(f => f !== url);
                    void dataStore.set(STORE_KEY, favorites);
                    messages.sendBotMessage(ctx.channelId, `Removed favorite (${favorites.length} remaining).`);
                } else {
                    if (favorites.length) native.copyToClipboard?.(favorites.join("\n"));
                    messages.sendBotMessage(
                        ctx.channelId,
                        favorites.length ? `Favorites (${favorites.length}):\n${favorites.slice(0, 10).join("\n")}` : "No favorited attachments yet.",
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
