const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    openOnClick: {
        type: OptionType.BOOLEAN,
        description: "Open videos in mpv when clicked. Hold Alt, Shift, Ctrl or Meta to play them inline.",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

const DISCORD_MEDIA_HOSTS = new Set([
    "cdn.discordapp.com",
    "media.discordapp.net",
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
]);

function discordMediaUrl(value: unknown): string | undefined {
    if (typeof value !== "string") return;
    try {
        const url = new URL(value);
        if (url.protocol === "https:" && !url.username && !url.password && !url.port && DISCORD_MEDIA_HOSTS.has(url.hostname)) {
            return url.href;
        }
    } catch {
        return;
    }
}

function extractMediaFromMessage(message: Record<string, any> | undefined): string | undefined {
    if (!message) return;
    const attachments: Record<string, any>[] = Array.isArray(message.attachments) ? message.attachments : [];
    for (const attachment of attachments) {
        if (/^(video|audio)\//.test(attachment.content_type ?? "") || /\.(?:mp4|webm|mov|mkv|avi|m4v|gifv|ogg|mp3|wav)(?:\?|$)/i.test(attachment.url ?? "")) {
            const url = discordMediaUrl(attachment.url);
            if (url) return url;
        }
    }
    for (const embed of message.embeds ?? []) {
        const url = discordMediaUrl(embed.video?.proxy_url) ?? discordMediaUrl(embed.video?.url);
        if (url) return url;
    }
}

function openMediaInMpv(event: Equicord.UiClickEvent) {
    const message = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;
    const url = discordMediaUrl(event.value) ?? extractMediaFromMessage(message);
    if (!url) {
        native.showToast?.("Select a Discord video or audio attachment.", "warning");
        return;
    }
    native.openExternal?.(`mpv://${url}`);
}


definePlugin({
    name: "OpenInMpv",
    description: "Opens video attachments and embeds in mpv.",
    tags: ["Media"],
    authors: [{ name: "greyxp1", id: "1233920168196046892" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/Play.svg",
                id: "vc-open-in-mpv",
                label: "Open in mpv",
                onClick: openMediaInMpv,
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Play.svg",
                id: "vc-open-media-mpv",
                label: "Open in mpv",
                onClick: openMediaInMpv,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "mpv",
            description: "Open a video URL (or latest video attachment in this channel) via mpv:// handler",
            usage: "/mpv [url]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const url = raw
                    ? discordMediaUrl(raw)
                    : stores.messages(ctx.channelId, 20).reverse().map(extractMediaFromMessage).find(Boolean);
                if (!url) return { reply: "Usage: /mpv <DiscordMediaUrl>" };
                native.openExternal?.(`mpv://${url}`);
                messages.sendBotMessage(ctx.channelId, "Sent the link to the registered mpv URL handler.");
                return { cancel: true };
            },
        },
    ],
});
