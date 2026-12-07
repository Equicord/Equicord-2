const { definePlugin, ui, stores, messages, native } = equicord;

const STICKER_EXT: Record<number, string> = {
    1: "png",
    2: "png",
    3: "json",
    4: "gif",
};

function dumpGuildAssets(guildId: string, kind: "emojis" | "stickers" | "all"): string[] {
    const guild = stores.guild(guildId);
    if (!guild) return [];
    const urls: string[] = [];

    if (kind === "emojis" || kind === "all") {
        const emojis: any[] = Array.isArray(guild.emojis) ? guild.emojis : [];
        for (const e of emojis) {
            if (!e?.id) continue;
            const ext = e.animated ? "gif" : "png";
            urls.push(`https://cdn.discordapp.com/emojis/${e.id}.${ext}?size=512&quality=lossless`);
        }
    }

    if (kind === "stickers" || kind === "all") {
        const stickers: any[] = Array.isArray(guild.stickers) ? guild.stickers : [];
        for (const s of stickers) {
            if (!s?.id) continue;
            const ext = STICKER_EXT[Number(s.format_type)] ?? "png";
            urls.push(`https://media.discordapp.net/stickers/${s.id}.${ext}`);
        }
    }

    return urls;
}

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
        const dumpFromEvent = (kind: "emojis" | "stickers") => (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
            if (!guildId) {
                native.showToast?.("GuildPickerDumper: no server in context (use /dumpguild <guildId>)", "warning");
                return;
            }
            const urls = dumpGuildAssets(guildId, kind);
            const guildName = stores.guild(guildId)?.name || guildId;
            if (urls.length === 0) {
                native.showToast?.(`GuildPickerDumper: no ${kind} found in ${guildName}`, "info");
                return;
            }
            native.copyToClipboard?.(urls.join("\n"));
            native.showToast?.(`GuildPickerDumper: copied ${urls.length} ${kind} URL(s) from ${guildName}`, "success");
        };
        cleanups.push(
            ui.contextMenus.add("guild-context", { icon: "icons/Download.svg", id: "emoji.download", label: "Copy Emoji Links", onClick: dumpFromEvent("emojis") }),
            ui.contextMenus.add("guild-context", { icon: "icons/Download.svg", id: "sticker.download", label: "Copy Sticker Links", onClick: dumpFromEvent("stickers") }),
        );
    },

    stop() {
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
                const urls = dumpGuildAssets(guildId, kind);
                if (urls.length === 0) {
                    messages.sendBotMessage(ctx.channelId, `No ${kind} found for server ${guildId}.`);
                    return { cancel: true };
                }
                native.copyToClipboard?.(urls.join("\n"));
                messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} ${kind} URL(s) from server ${guildId} to clipboard.`);
                return { cancel: true };
            },
        },
    ],
});
