const { definePlugin } = equicord;

const TIDAL_RE = /https?:\/\/(?:listen\.)?tidal\.com\/(?:browse\/)?(track|album|playlist|video)\/([a-zA-Z0-9-]+)/i;

interface TidalInfo {
    title: string;
    author: string;
    thumb?: string;
    url: string;
}

const cache = new Map<string, TidalInfo>();
const inFlight = new Set<string>();

function prefetchTidal(url: string): void {
    if (cache.has(url) || inFlight.has(url)) return;
    inFlight.add(url);
    fetch(`https://oembed.tidal.com/oembed?url=${encodeURIComponent(url)}`)
        .then(res => (res.ok ? res.json() : null))
        .then(data => {
            if (!data || typeof data.title !== "string") return;
            cache.set(url, {
                title: data.title,
                author: typeof data.author_name === "string" ? data.author_name : "TIDAL",
                thumb: typeof data.thumbnail_url === "string" ? data.thumbnail_url : undefined,
                url,
            });
        })
        .catch(() => {})
        .finally(() => inFlight.delete(url));
}

definePlugin({
    name: "TidalEmbeds",
    description: "Embeds TIDAL songs to make them playable in Discord.",
    authors: [{ name: "vMohammad", id: "840854894881538079" }],
    tags: ["Appearance", "Chat", "Media"],

    stop() {
        cache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content !== "string" || !msg.content.includes("tidal.com")) return;
            const m = TIDAL_RE.exec(msg.content);
            if (!m) return;
            const url = m[0];
            const info = cache.get(url);
            if (!info) {
                prefetchTidal(url);
                return;
            }
            if (!Array.isArray(msg.embeds)) msg.embeds = [];
            msg.embeds.push({
                type: "rich",
                title: info.title,
                url: info.url,
                description: `Listen on TIDAL · ${info.author}`,
                color: 0x00ffff,
                ...(info.thumb ? { thumbnail: { url: info.thumb } } : {}),
                footer: { text: "TIDAL" },
            });
            return msg;
        },
    },
});
