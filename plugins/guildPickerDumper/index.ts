const { definePlugin, ui, stores, messages, native, RestAPI } = equicord;

const STICKER_EXT: Record<number, string> = {
    1: "png",
    2: "apng",
    3: "json",
    4: "gif",
};

function formatEmojiUrls(emojis: any[]): string[] {
    const urls: string[] = [];
    for (const e of emojis) {
        if (!e?.id) continue;
        const ext = e.animated ? "gif" : "png";
        urls.push(`https://cdn.discordapp.com/emojis/${e.id}.${ext}?size=512&quality=lossless`);
    }
    return urls;
}

function formatStickerUrls(stickers: any[]): string[] {
    const urls: string[] = [];
    for (const s of stickers) {
        if (!s?.id) continue;
        const formatType = Number(s.format_type);
        const ext = STICKER_EXT[formatType] ?? "png";
        const urlExt = formatType === 2 ? "png" : ext;
        urls.push(`https://media.discordapp.net/stickers/${s.id}.${urlExt}?size=4096&lossless=true`);
    }
    return urls;
}

function dumpCachedGuildAssets(guildId: string, kind: "emojis" | "stickers" | "all"): string[] {
    const guild = stores.guild(guildId);
    if (!guild) return [];
    const urls: string[] = [];
    if (kind === "emojis" || kind === "all") {
        if (Array.isArray(guild.emojis)) urls.push(...formatEmojiUrls(guild.emojis));
    }
    if (kind === "stickers" || kind === "all") {
        if (Array.isArray(guild.stickers)) urls.push(...formatStickerUrls(guild.stickers));
    }
    return urls;
}

async function fetchGuildAssetsFallback(guildId: string, kind: "emojis" | "stickers" | "all"): Promise<string[]> {
    const urls: string[] = [];
    if (kind === "emojis" || kind === "all") {
        try {
            const res = await RestAPI.get<any[]>({ url: `/guilds/${guildId}/emojis` });
            if (Array.isArray(res.body)) urls.push(...formatEmojiUrls(res.body));
        } catch {
            // ignore
        }
    }
    if (kind === "stickers" || kind === "all") {
        try {
            const res = await RestAPI.get<any[]>({ url: `/guilds/${guildId}/stickers` });
            if (Array.isArray(res.body)) urls.push(...formatStickerUrls(res.body));
        } catch {
            // ignore
        }
    }
    return urls;
}

let active = false;
const cleanups: (() => void)[] = [];

definePlugin({
    name: "GuildPickerDumper",
    description: "Context menu to dump and download a server's emojis and stickers.",
    tags: ["Emotes", "Servers", "Utility"],
    authors: [
        { name: "Cortex", id: "913205935319691335" },
        { name: "Samwich", id: "976176454511509554" },
        { name: "synthxcx", id: "1116836557396119613" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        active = true;
        const dumpFromEvent = (kind: "emojis" | "stickers") => async (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
            if (!guildId) {
                native.showToast?.("GuildPickerDumper: no server in context (use /dumpguild <guildId>)", "warning");
                return;
            }
            let urls = dumpCachedGuildAssets(guildId, kind);
            if (urls.length === 0) {
                urls = await fetchGuildAssetsFallback(guildId, kind);
                if (!active) return;
            }
            const guildName = stores.guild(guildId)?.name || guildId;
            if (urls.length === 0) {
                native.showToast?.(`GuildPickerDumper: no ${kind} found in ${guildName}`, "info");
                return;
            }
            native.copyToClipboard?.(urls.join("\n"));
            native.showToast?.(`GuildPickerDumper: copied ${urls.length} ${kind} URL(s) from ${guildName}`, "success");
        };

        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    icon: "icons/Download.svg",
                    id: "emoji.download",
                    label: "Download Emojis",
                    subtext: "Copy emoji CDN links",
                    onClick: dumpFromEvent("emojis"),
                }),
                ui.contextMenus.add(navId, {
                    icon: "icons/Download.svg",
                    id: "sticker.download",
                    label: "Download Stickers",
                    subtext: "Copy sticker CDN links",
                    onClick: dumpFromEvent("stickers"),
                }),
            );
        }
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "dumpguild",
            description: "Copy all emoji and/or sticker CDN URLs for a server to your clipboard",
            usage: "/dumpguild <guildId> [emojis|stickers|all]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const kindRaw = (ctx.args[1] || "all").toLowerCase();
                const kind = kindRaw === "emojis" || kindRaw === "stickers" ? kindRaw : "all";
                if (!guildId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /dumpguild <guildId> [emojis|stickers|all]");
                    return { cancel: true };
                }
                const urls = dumpCachedGuildAssets(guildId, kind);
                if (urls.length > 0) {
                    native.copyToClipboard?.(urls.join("\n"));
                    messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} ${kind} URL(s) from server ${guildId} to clipboard.`);
                    return { cancel: true };
                }
                void fetchGuildAssetsFallback(guildId, kind).then(fetched => {
                    if (!active) return;
                    if (fetched.length === 0) {
                        messages.sendBotMessage(ctx.channelId, `No ${kind} found for server ${guildId}.`);
                        return;
                    }
                    native.copyToClipboard?.(fetched.join("\n"));
                    messages.sendBotMessage(ctx.channelId, `Copied ${fetched.length} ${kind} URL(s) from server ${guildId} to clipboard.`);
                });
                return { cancel: true };
            },
        },
    ],
});
