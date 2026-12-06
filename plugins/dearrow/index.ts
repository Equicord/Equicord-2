const { OptionType, definePlugin, definePluginSettings } = equicord;

const embedUrlRe = /(?:youtube\.com\/(?:embed\/|watch\?v=)|youtu\.be\/)([a-zA-Z0-9_-]{11})/;

interface Branding {
    title?: string;
    thumb?: string;
}

const cache = new Map<string, Branding>();
const inFlight = new Set<string>();

const settings = definePluginSettings({
    hideButton: {
        description: "Hides the Dearrow button from YouTube embeds",
        type: OptionType.BOOLEAN,
        default: false,
    },
    replaceElements: {
        description: "Choose which elements of the embed will be replaced",
        type: OptionType.SELECT,
        options: [
            { label: "Everything (Titles & Thumbnails)", value: 0, default: true },
            { label: "Titles", value: 1 },
            { label: "Thumbnails", value: 2 },
        ],
    },
    dearrowByDefault: {
        description: "Dearrow videos automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

function prefetchBranding(videoId: string): void {
    if (cache.has(videoId) || inFlight.has(videoId)) return;
    inFlight.add(videoId);
    fetch(`https://sponsor.ajay.app/api/branding?videoID=${videoId}`)
        .then(res => (res.ok ? res.json() : null))
        .then(data => {
            if (!data) return;
            const entry: Branding = {};
            const titleObj = data.titles?.[0];
            if (titleObj && titleObj.votes >= 0 && typeof titleObj.title === "string") {
                entry.title = titleObj.title.replace(/(^|\s)>(\S)/g, "$1$2");
            }
            const thumbObj = data.thumbnails?.[0];
            if (thumbObj && thumbObj.votes >= 0 && typeof thumbObj.timestamp === "number") {
                entry.thumb = `https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID=${videoId}&time=${thumbObj.timestamp}`;
            }
            if (cache.size >= 500) {
                const oldest = cache.keys().next().value;
                if (oldest !== undefined) cache.delete(oldest);
            }
            cache.set(videoId, entry);
        })
        .catch(() => {})
        .finally(() => inFlight.delete(videoId));
}

function applyDearrow(msg: Record<string, any>): boolean {
    if (!settings.store.dearrowByDefault || !Array.isArray(msg?.embeds)) return false;
    let changed = false;
    for (const embed of msg.embeds) {
        if (!embed || embed.provider?.name !== "YouTube") continue;
        const src = embed.video?.url ?? embed.url;
        if (typeof src !== "string") continue;
        const videoId = embedUrlRe.exec(src)?.[1];
        if (!videoId) continue;

        const branding = cache.get(videoId);
        if (!branding) {
            prefetchBranding(videoId);
            continue;
        }
        if (branding.title && settings.store.replaceElements !== 2 && embed.title !== branding.title) {
            embed.title = branding.title;
            changed = true;
        }
        if (branding.thumb && settings.store.replaceElements !== 1 && embed.thumbnail) {
            if (embed.thumbnail.proxy_url !== branding.thumb) {
                embed.thumbnail.proxy_url = branding.thumb;
                embed.thumbnail.url = branding.thumb;
                changed = true;
            }
        }
    }
    return changed;
}

definePlugin({
    name: "Dearrow",
    description: "Makes YouTube embed titles and thumbnails less sensationalist, powered by Dearrow",
    authors: [{ name: "V", id: "343383572805058560" }],
    tags: ["Media", "Utility"],
    settings,

    stop() {
        cache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (applyDearrow(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (applyDearrow(data)) return data;
        },
    },
});
