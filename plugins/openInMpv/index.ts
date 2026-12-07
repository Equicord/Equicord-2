const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    openOnClick: {
        type: OptionType.BOOLEAN,
        description: "Open videos in mpv when clicked. Hold Alt, Shift, Ctrl or Meta to play them inline.",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

function extractMediaFromMessage(msg: Record<string, any> | undefined): string {
    if (!msg) return "";
    if (Array.isArray(msg.attachments)) {
        const videoAtt = msg.attachments.find((a: any) =>
            String(a?.content_type ?? "").startsWith("video/")
            || /\.(?:mp4|webm|mov|mkv|avi|m4v|gifv)(?:\?|$)/i.test(String(a?.url ?? "")),
        );
        if (videoAtt?.url) return String(videoAtt.url);
        const anyMedia = msg.attachments.find((a: any) => a?.url);
        if (anyMedia?.url) return String(anyMedia.url);
    }
    if (Array.isArray(msg.embeds)) {
        for (const emb of msg.embeds) {
            if (emb?.video?.url) return String(emb.video.url);
            if (emb?.url) return String(emb.url);
        }
    }
    const match = String(msg.content ?? "").match(/https?:\/\/\S+/);
    return match ? match[0] : "";
}

function findMediaUrl(channelId?: string, messageId?: string): string {
    if (channelId && messageId) {
        const direct = extractMediaFromMessage(stores.message(channelId, messageId));
        if (direct) return direct;
    }
    if (channelId) {
        const recent = stores.messages(channelId, 20).reverse();
        for (const msg of recent) {
            const url = extractMediaFromMessage(msg);
            if (url) return url;
        }
    }
    return "";
}

function openMediaInMpv(event: Equicord.UiClickEvent) {
    const url = findMediaUrl(event.channelId, event.messageId);
    if (!url) {
        native.showToast?.("OpenInMpv: no video or media URL found on this message.", "warning");
        return;
    }
    native.openExternal?.(url);
    native.copyToClipboard?.(url);
    native.showToast?.(`Opened in mpv: ${url}`, "success");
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
                id: "vc-open-in-mpv",
                label: "Open in mpv",
                onClick: openMediaInMpv,
            }),
            ui.contextMenus.add("image-context", {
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
                const url = ctx.rawArgs.trim() || findMediaUrl(ctx.channelId);
                if (!url) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mpv <videoUrl>");
                    return { cancel: true };
                }
                native.openExternal?.(url);
                messages.sendBotMessage(ctx.channelId, `Opened media URL: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
