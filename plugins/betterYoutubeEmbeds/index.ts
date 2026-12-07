const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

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

function videoLink(input: unknown) {
    if (typeof input !== "string") return;
    const url = URL.parse(input);
    if (!url || url.protocol !== "https:") return;
    if (url.hostname === "youtu.be" && /^\/[\w-]{11}$/.test(url.pathname)) return url.href;
    if (!["youtube.com", "www.youtube.com", "m.youtube.com"].includes(url.hostname)) return;
    const id = url.searchParams.get("v") ?? /^\/(?:embed|shorts|live)\/([\w-]{11})$/.exec(url.pathname)?.[1];
    if (id && /^[\w-]{11}$/.test(id)) return `https://www.youtube.com/watch?v=${id}`;
}

function showVideo(event: Equicord.UiClickEvent) {
    if (!event.channelId || !event.messageId) return;
    const message = stores.message(event.channelId, event.messageId);
    if (!message) return;
    const embed = message.embeds?.find((item: { url?: string }) => videoLink(item.url));
    const url = videoLink(embed?.url) ?? String(message.content ?? "").split(/\s+/).map(videoLink).find(Boolean);
    if (!url) {
        native.showToast?.("This message has no YouTube video.", "info");
        return;
    }
    const title = embed?.title || "YouTube video";
    const description = settings.store.youtubeDescription && embed?.description ? `${embed.description}\n\n${url}` : url;
    if (settings.store.fixBlockedEmbeds) {
        ui.modals.confirm({ title, body: description, confirmText: "Open on YouTube", onConfirm() { native.openExternal?.(url); } });
    } else if (settings.store.youtubeDescription) {
        ui.modals.alert(title, description);
    }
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
            label: "YouTube video details",
            icon: "icons/Play.svg",
            onClick: showVideo,
        });
    },
    stop() {
        removeMenu?.();
        removeMenu = undefined;
    },
});
