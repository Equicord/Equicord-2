const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    lastWidth: {
        type: OptionType.NUMBER,
        default: 480,
        hidden: true,
        description: "",
    },
    lastHeight: {
        type: OptionType.NUMBER,
        default: 480,
        hidden: true,
        description: "",
    },
    lastCaptionMode: {
        type: OptionType.STRING,
        default: "none",
        hidden: true,
        description: "",
    },
    lastCaptionText: {
        type: OptionType.STRING,
        default: "",
        hidden: true,
        description: "",
    },
    lastCaptionSize: {
        type: OptionType.NUMBER,
        default: 36,
        hidden: true,
        description: "",
    },
    lastFontFamily: {
        type: OptionType.STRING,
        default: "Impact",
        hidden: true,
        description: "",
    },
    lastBubbleTipBase: {
        type: OptionType.NUMBER,
        default: 0.5,
        hidden: true,
        description: "",
    },
    maxWidth: {
        type: OptionType.NUMBER,
        default: 1024,
        description: "Maximum auto-fit width.",
    },
    maxHeight: {
        type: OptionType.NUMBER,
        default: 576,
        description: "Maximum auto-fit height.",
    },
});

const cleanups: Array<() => void> = [];
const CAPTION_MODES = ["none", "top", "bottom", "speech-bubble"] as const;

function extractMediaUrl(event: Equicord.UiClickEvent): string | null {
    const msg = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;
    if (Array.isArray(msg?.attachments)) {
        for (const a of msg.attachments) {
            const url = a?.url || a?.proxy_url;
            if (typeof url === "string" && url) return url;
        }
    }
    if (Array.isArray(msg?.embeds)) {
        for (const e of msg.embeds) {
            const url = e?.video?.url || e?.image?.url || e?.thumbnail?.url;
            if (typeof url === "string" && url) return url;
        }
    }
    if (typeof event.target === "string" && /^https?:\/\//i.test(event.target)) {
        return event.target;
    }
    const clip = (native.readClipboard?.() || "").trim();
    if (/^https?:\/\/\S+$/i.test(clip)) return clip;
    return null;
}

function openGifMakerModal(modeLabel: string, event: Equicord.UiClickEvent): void {
    const mediaUrl = extractMediaUrl(event);
    const width = Math.min(Number(settings.store.lastWidth || 480), Number(settings.store.maxWidth || 1024));
    const height = Math.min(Number(settings.store.lastHeight || 480), Number(settings.store.maxHeight || 576));
    const currentMode = String(settings.store.lastCaptionMode || "none");
    const nextIdx = (CAPTION_MODES.indexOf(currentMode as any) + 1) % CAPTION_MODES.length;
    const nextMode = CAPTION_MODES[nextIdx];

    if (mediaUrl) native.copyToClipboard?.(mediaUrl);

    const lines = [
        `Source: ${mediaUrl ? `${mediaUrl} (copied)` : "No media URL detected in context"}`,
        `Target size: ${width}×${height} (max ${settings.store.maxWidth}×${settings.store.maxHeight})`,
        `Caption mode: ${currentMode} | Font: ${settings.store.lastFontFamily} (${settings.store.lastCaptionSize}px)`,
    ];
    if (settings.store.lastCaptionText) {
        lines.push(`Last caption: "${settings.store.lastCaptionText}"`);
    }

    ui.modals.confirm({
        title: `GifMaker — ${modeLabel}`,
        body: lines.join("\n"),
        confirmText: `Switch Caption Mode → ${nextMode}`,
        onConfirm() {
            settings.store.lastCaptionMode = nextMode;
            settings.store.lastWidth = width;
            settings.store.lastHeight = height;
            native.showToast?.(`GifMaker: caption mode set to "${nextMode}" (${width}×${height})`, "success");
        },
    });
}

definePlugin({
    name: "GifMaker",
    description: "Create and caption GIFs from any media in chat or the GIF picker.",
    tags: ["Emotes", "Media"],
    authors: [
        { name: "Leon135", id: "309275452231385088" },
        { name: "Benjii", id: "463702169443368970" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("image-context", {
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("gif-picker", {
                id: "gif-maker-edit",
                label: "Edit GIF",
                onClick(event) {
                    openGifMakerModal("Edit GIF", event);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
