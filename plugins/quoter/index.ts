const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    quoteFont: {
        type: OptionType.SELECT,
        description: "Font for quote text (author/username always use M PLUS Rounded 1c)",
        options: [
            { label: "M PLUS Rounded 1c", value: "M PLUS Rounded 1c", default: true },
            { label: "Open Sans", value: "Open Sans" },
            { label: "Momo Signature", value: "Momo Signature" },
            { label: "Lora", value: "Lora" },
            { label: "Merriweather", value: "Merriweather" },
        ],
    },
    watermark: {
        type: OptionType.STRING,
        description: "Custom watermark text (max 32 characters)",
        default: "Made with Equicord",
    },
    grayscale: {
        type: OptionType.BOOLEAN,
        description: "Enable grayscale by default",
        default: true,
        hidden: true,
    },
    showWatermark: {
        type: OptionType.BOOLEAN,
        description: "Show watermark by default",
        default: false,
        hidden: true,
    },
    saveAsGif: {
        type: OptionType.BOOLEAN,
        description: "Save as GIF by default",
        default: false,
        hidden: true,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "Quoter",
    description: "Adds the ability to create an inspirational quote image from a message.",
    tags: ["Chat"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "thororen", id: "848339671629299742" },
        { name: "neoarz", id: "218675193592283137" },
        { name: "prism", id: "390884143749136386" },
    ],
    settings,

    start() {
        const quoteLatest = (event?: { messageId?: string; channelId?: string }) => {
            let msg: any;
            if (event?.channelId && event?.messageId) {
                msg = stores.message(event.channelId, event.messageId);
            }
            if (!msg?.content && event?.channelId) {
                msg = stores.messages(event.channelId, 1)[0];
            }
            if (!msg?.content) {
                for (const c of stores.channels()) {
                    const recent = stores.messages(c.id, 1)[0];
                    if (recent?.content) { msg = recent; break; }
                }
            }
            if (!msg?.content) {
                native.showToast?.("Quoter: no cached text message yet", 2);
                return;
            }
            const author = msg.author?.global_name || msg.author?.username || "Unknown";
            const year = msg.timestamp ? String(msg.timestamp).slice(0, 4) : String(new Date().getFullYear());
            const wm = settings.store.showWatermark && settings.store.watermark ? `\n— ${settings.store.watermark}` : "";
            const formatted = `> "${msg.content}"\n— **${author}**, ${year}${wm}`;
            native.copyToClipboard?.(formatted);
            native.showToast?.("Quoter: copied formatted quote to clipboard", 1);
        };
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "vc-quote-message",
                label: "Quote",
                onClick: quoteLatest,
            }),
            ui.messagePopover.add("quoter", { label: "Quote", onClick: quoteLatest }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "quote",
            description: "Format a cached message as an attributed quote and copy it to clipboard",
            usage: "/quote [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId ? stores.message(ctx.channelId, msgId) : stores.messages(ctx.channelId, 1)[0];
                if (!msg?.content) {
                    messages.sendBotMessage(ctx.channelId, "Quoter: no cached text message found.");
                    return { cancel: true };
                }
                const author = msg.author?.global_name || msg.author?.username || "Unknown";
                const year = msg.timestamp ? String(msg.timestamp).slice(0, 4) : String(new Date().getFullYear());
                const wm = settings.store.showWatermark && settings.store.watermark ? `\n— ${settings.store.watermark}` : "";
                const formatted = `> "${msg.content}"\n— **${author}**, ${year}${wm}`;
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `Copied quote:\n${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
