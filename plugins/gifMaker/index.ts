const { OptionType, definePlugin, definePluginSettings, ui, stores, native, RestAPI } = equicord;

const DEFAULT_OPTIONS = {
    width: 256,
    height: 256,
    captionMode: "none",
    captionText: "",
    captionSize: 40,
    fontFamily: "Arial",
    bubbleTipBase: 0.1,
} as const;

const settings = definePluginSettings({
    lastWidth: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.width,
        hidden: true,
        description: "",
    },
    lastHeight: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.height,
        hidden: true,
        description: "",
    },
    lastCaptionMode: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.captionMode,
        hidden: true,
        description: "",
    },
    lastCaptionText: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.captionText,
        hidden: true,
        description: "",
    },
    lastCaptionSize: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.captionSize,
        hidden: true,
        description: "",
    },
    lastFontFamily: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.fontFamily,
        hidden: true,
        description: "",
    },
    lastBubbleTipBase: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.bubbleTipBase,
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
const CAPTION_MODES = ["none", "caption", "speechbubble"] as const;
const MEDIA_TYPES = ["image/png", "image/jpeg", "image/jpg", "image/webp", "image/gif", "video/mp4", "video/webm", "video/quicktime"];
const MEDIA_EXT_RE = /\.(png|jpe?g|webp|gif|mp4|webm|mov)([?#]|$)/i;
const VIDEO_EXT_RE = /\.(mp4|webm|mov|m4v)([?#]|$)/i;
const GIF_EXT_RE = /\.gif([?#]|$)/i;

interface MediaInfo {
    url: string;
    isVideo: boolean;
    sourceWidth?: number;
    sourceHeight?: number;
}

function ensureGifUrl(url: string): string {
    if (GIF_EXT_RE.test(url)) return url;
    try {
        const parsed = new URL(url);
        const host = parsed.hostname;
        if (host.includes("tenor.com")) {
            const segs = parsed.pathname.split("/").filter(Boolean);
            const file = segs[segs.length - 1];
            if (!file || !/\.mp4$/i.test(file)) return url;
            const id = segs[segs.length - 2];
            const gifId = id?.replace(/Po$/, "d").replace(/P1$/, "AM");
            if (!id || gifId === id) return url;
            segs[segs.length - 2] = gifId;
            segs[segs.length - 1] = file.replace(/\.mp4$/i, ".gif");
            parsed.pathname = "/" + segs.join("/");
            return parsed.href;
        }
        if (host.includes("giphy.com")) {
            const last = parsed.pathname.split("/").filter(Boolean).pop();
            const gifId = last?.split("-").pop() ?? "";
            if (/^[A-Za-z0-9]{10,}$/.test(gifId)) return `https://i.giphy.com/${gifId}.gif`;
        }
    } catch { /* ignore invalid URL */ }
    return url;
}

function stripDiscordFormatParam(url: string): string {
    try {
        const parsed = new URL(url);
        if (/discord(app)?\.(com|net|gg)/i.test(parsed.hostname)) {
            parsed.searchParams.delete("format");
            parsed.searchParams.delete("animated");
            parsed.searchParams.delete("width");
            parsed.searchParams.delete("height");
        }
        return parsed.href;
    } catch {
        return url;
    }
}

function getInitialSize(sourceWidth?: number, sourceHeight?: number): [number, number] {
    const maxW = Number(settings.store.maxWidth || 1024);
    const maxH = Number(settings.store.maxHeight || 576);
    if (sourceWidth && sourceHeight && sourceWidth > 0 && sourceHeight > 0) {
        if (sourceWidth <= maxW && sourceHeight <= maxH) return [sourceWidth, sourceHeight];
        const scale = Math.min(maxW / sourceWidth, maxH / sourceHeight);
        return [Math.round(sourceWidth * scale), Math.round(sourceHeight * scale)];
    }
    return [
        Math.min(Number(settings.store.lastWidth || DEFAULT_OPTIONS.width), maxW),
        Math.min(Number(settings.store.lastHeight || DEFAULT_OPTIONS.height), maxH),
    ];
}

async function extractMediaInfo(event: Equicord.UiClickEvent, fromGifPicker = false): Promise<MediaInfo | null> {
    const msg = event.channelId && event.messageId
        ? (stores.message(event.channelId, event.messageId) ?? await RestAPI.get<Record<string, any>[]>({
            url: `/channels/${event.channelId}/messages`,
            query: { around: event.messageId, limit: 1 },
        }).then(res => res.body?.find(m => m.id === event.messageId)).catch(() => undefined))
        : undefined;

    if (Array.isArray(msg?.attachments)) {
        const att = msg.attachments.find((a: any) =>
            MEDIA_TYPES.some(t => a?.content_type?.startsWith(t))
            || MEDIA_EXT_RE.test(a?.proxy_url ?? a?.url ?? ""),
        );
        const url = att?.proxy_url || att?.url;
        if (typeof url === "string" && url) {
            return {
                url,
                isVideo: (String(att?.content_type || "").startsWith("video/") || VIDEO_EXT_RE.test(url)) && !GIF_EXT_RE.test(url),
                sourceWidth: att?.width,
                sourceHeight: att?.height,
            };
        }
    }

    const contentUrl = typeof msg?.content === "string"
        ? msg.content.match(/\bhttps?:\/\/\S+?\.gif(?:[?#][^\s.,;:!?)\]}"'»]*)?(?=$|\s|[,;:!?)\]}>"'»]|\.(?=\s|$))/i)?.[0]
        : undefined;
    if (contentUrl) return { url: contentUrl, isVideo: false };

    if (Array.isArray(msg?.embeds)) {
        for (const e of msg.embeds) {
            const img = e?.image ?? e?.thumbnail;
            const iurl = img?.proxy_url ?? img?.url;
            const gifUrl = [e?.url, iurl].find(u => typeof u === "string" && GIF_EXT_RE.test(u));
            if (gifUrl) return { url: gifUrl, isVideo: false, sourceWidth: img?.width, sourceHeight: img?.height };
            const vid = e?.video;
            const vurl = vid?.proxy_url ?? vid?.url;
            if (typeof vurl === "string" && vurl) {
                return { url: vurl, isVideo: true, sourceWidth: vid?.width, sourceHeight: vid?.height };
            }
            if (typeof iurl === "string" && iurl) {
                return { url: iurl, isVideo: false, sourceWidth: img?.width, sourceHeight: img?.height };
            }
        }
    }

    if (event.value && /^https?:\/\/\S+$/i.test(event.value)) {
        const raw = fromGifPicker ? stripDiscordFormatParam(ensureGifUrl(event.value)) : event.value;
        return { url: raw, isVideo: VIDEO_EXT_RE.test(raw) && !GIF_EXT_RE.test(raw) };
    }
    return null;
}

async function openGifMakerModal(modeLabel: string, event: Equicord.UiClickEvent, fromGifPicker = false): Promise<void> {
    const info = await extractMediaInfo(event, fromGifPicker);
    const [width, height] = getInitialSize(info?.sourceWidth, info?.sourceHeight);
    const currentMode = CAPTION_MODES.includes(settings.store.lastCaptionMode as any)
        ? settings.store.lastCaptionMode
        : DEFAULT_OPTIONS.captionMode;
    const nextIdx = (CAPTION_MODES.indexOf(currentMode as any) + 1) % CAPTION_MODES.length;
    const nextMode = CAPTION_MODES[nextIdx];

    if (info?.url) native.copyToClipboard?.(info.url);

    const lines = [
        `Source: ${info?.url ? `${info.url} (${info.isVideo ? "video" : "image"}, copied)` : "No media URL detected in context"}`,
        `Target size: ${width}×${height} (max ${settings.store.maxWidth}×${settings.store.maxHeight})`,
        `Caption mode: ${currentMode} | Font: ${settings.store.lastFontFamily} (${settings.store.lastCaptionSize}px)`,
    ];
    if (currentMode === "speechbubble") {
        lines.push(`Speech bubble tip base: ${Math.round(Number(settings.store.lastBubbleTipBase ?? 0.1) * 100)}%`);
    }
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
                icon: "icons/Gif.svg",
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    void openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Gif.svg",
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    void openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("gif-picker", {
                icon: "icons/Remix.svg",
                id: "gif-maker-edit",
                label: "Edit GIF",
                onClick(event) {
                    void openGifMakerModal("Edit GIF", event, true);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
