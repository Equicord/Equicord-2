const { OptionType, definePlugin, definePluginSettings, native, RestAPI, stores, ui } = equicord;

const settings = definePluginSettings({
    fixBlockedEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Restore videos blocked from displaying in Discord, for example by UMG",
        default: true,
        restartNeeded: true,
    },
    blockAds: {
        type: OptionType.BOOLEAN,
        description: "Blocks ads in YouTube embeds and WatchTogether. Video may take some seconds to load, due to YouTube's anti-ad measures",
        default: true,
    },
    youtubeDescription: {
        type: OptionType.BOOLEAN,
        description: "Adds descriptions to youtube video embeds",
        default: false,
        restartNeeded: true,
    },
});

let removeMenu: (() => void) | undefined;

function extractVideoInfo(input: unknown): { id: string; watchUrl: string; nocookieUrl: string; } | undefined {
    if (typeof input !== "string") return;
    const cleaned = input.trim().replace(/^<+/, "").replace(/[>.,!?;:)'"]+$/, "");
    const url = URL.parse(cleaned);
    if (!url || (url.protocol !== "https:" && url.protocol !== "http:")) return;

    let id: string | undefined;
    if (url.hostname === "youtu.be") {
        id = /^\/([\w-]{11})(?:\/|$)/.exec(url.pathname)?.[1];
    } else if (["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "www.youtube-nocookie.com"].includes(url.hostname)) {
        id = url.searchParams.get("v") ?? /^\/(?:embed|shorts|live)\/([\w-]{11})(?:\/|$)/.exec(url.pathname)?.[1];
    }
    if (!id || !/^[\w-]{11}$/.test(id)) return;

    const t = url.searchParams.get("t");
    const suffix = t ? `&t=${encodeURIComponent(t)}` : "";
    return {
        id,
        watchUrl: `https://www.youtube.com/watch?v=${id}${suffix}`,
        nocookieUrl: `https://www.youtube-nocookie.com/embed/${id}`,
    };
}

async function resolveMessage(channelId: string, messageId: string): Promise<Record<string, any> | undefined> {
    const cached = stores.message(channelId, messageId);
    if (cached) return cached;
    try {
        const res = await RestAPI.get<Record<string, any>[]>({
            url: `/channels/${channelId}/messages`,
            query: { around: messageId, limit: 1 },
        });
        return Array.isArray(res.body) ? res.body.find(m => m?.id === messageId) : undefined;
    } catch {
        return undefined;
    }
}

async function showVideo(event: Equicord.UiClickEvent) {
    if (!event.channelId || !event.messageId) return;
    const message = await resolveMessage(event.channelId, event.messageId);
    if (!message) {
        native.showToast?.("Could not load message details.", "warning");
        return;
    }

    const embed = Array.isArray(message.embeds)
        ? message.embeds.find((item: { url?: string; video?: { url?: string; }; }) =>
            extractVideoInfo(item?.url) || extractVideoInfo(item?.video?.url))
        : undefined;

    const info =
        extractVideoInfo(embed?.url)
        ?? extractVideoInfo(embed?.video?.url)
        ?? String(message.content ?? "").split(/\s+/).map(extractVideoInfo).find(Boolean);

    if (!info) {
        native.showToast?.("This message has no YouTube video.", "info");
        return;
    }

    const title = embed?.title || "YouTube Video";
    const lines: string[] = [];
    if (settings.store.youtubeDescription && embed?.description) {
        lines.push(String(embed.description), "");
    }
    lines.push(`Watch: ${info.watchUrl}`);
    if (settings.store.fixBlockedEmbeds) {
        lines.push(`Privacy Embed: ${info.nocookieUrl}`);
    }

    ui.modals.confirm({
        title,
        body: lines.join("\n"),
        confirmText: "Open on YouTube",
        onConfirm() {
            native.openExternal?.(info.watchUrl);
        },
    });
}

definePlugin({
    name: "BetterYouTubeEmbeds",
    description: "Block ads & bypass UMG blocks",
    tags: ["Media", "Utility"],
    authors: [
        { name: "coolelectronics", id: "696392247205298207" },
        { name: "lillith <3", id: "799319081723232267" },
        { name: "V", id: "343383572805058560" },
        { name: "arHSM", id: "841509053422632990" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "better-youtube-open",
            label: "YouTube Video Details",
            icon: "icons/YoutubeNeutral.svg",
            onClick(event) {
                void showVideo(event);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = undefined;
    },
});
