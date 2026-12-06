const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    openOnClick: {
        type: OptionType.BOOLEAN,
        description: "Open videos in mpv when clicked. Hold Alt, Shift, Ctrl or Meta to play them inline.",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "OpenInMpv",
    description: "Opens video attachments and embeds in mpv.",
    tags: ["Media"],
    authors: [{ name: "greyxp1", id: "1233920168196046892" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-open-in-mpv", label: "Open in mpv" }),
            ui.contextMenus.add("image-context", { id: "vc-open-media-mpv", label: "Open in mpv" }),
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
                let url = ctx.rawArgs.trim();
                if (!url) {
                    const recent = stores.messages(ctx.channelId, 20).reverse();
                    for (const msg of recent) {
                        const att = Array.isArray(msg?.attachments)
                            ? msg.attachments.find((a: any) => String(a?.content_type ?? "").startsWith("video/"))
                            : undefined;
                        if (att?.url) {
                            url = String(att.url);
                            break;
                        }
                    }
                }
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
