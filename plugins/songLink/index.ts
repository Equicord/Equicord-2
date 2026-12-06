const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

const PROVIDERS: Record<string, { name: string; native?: boolean }> = {
    amazonMusic: { name: "Amazon Music" },
    spotify: { name: "Spotify", native: true },
    itunes: { name: "iTunes", native: true },
    appleMusic: { name: "Apple Music", native: true },
    youtube: { name: "YouTube" },
    youtubeMusic: { name: "YouTube Music" },
    google: { name: "Google" },
    googleMusic: { name: "Google Music" },
    pandora: { name: "Pandora" },
    deezer: { name: "Deezer" },
    tidal: { name: "Tidal", native: true },
    amazonStore: { name: "Amazon Store" },
    soundcloud: { name: "SoundCloud" },
    napster: { name: "Napster" },
    yandex: { name: "Yandex" },
    spinrilla: { name: "Spinrilla" },
    audius: { name: "Audius" },
    audiomack: { name: "Audiomack" },
    anghami: { name: "Anghami" },
    boomplay: { name: "Boomplay" },
    bandcamp: { name: "Bandcamp" },
};

type ServiceCfg = Record<string, { enabled: boolean; openInNative: boolean }>;

const DEFAULT_SERVICES: ServiceCfg = Object.fromEntries(
    Object.entries(PROVIDERS).map(([key, info]) => [key, { enabled: true, openInNative: Boolean(info.native) }]),
);

const MUSIC_URL_RE = /https?:\/\/(?:open\.spotify\.com\/(?:track|album)\/|music\.apple\.com\/|music\.youtube\.com\/|soundcloud\.com\/|tidal\.com\/|deezer\.com\/)\S+/i;

const linkCache = new Map<string, { title?: string; artist?: string; pageUrl: string; links: Record<string, string> }>();
const inFlight = new Set<string>();

function getServices(): ServiceCfg {
    const raw = settings.store.servicesSettings;
    if (raw && typeof raw === "object" && !Array.isArray(raw)) {
        return { ...DEFAULT_SERVICES, ...(raw as ServiceCfg) };
    }
    return { ...DEFAULT_SERVICES };
}

async function fetchSongLink(url: string) {
    const cached = linkCache.get(url);
    if (cached) return cached;
    const country = (settings.store.userCountry || "US").trim().toUpperCase().slice(0, 2) || "US";
    const api = `https://api.song.link/v1-alpha.1/links?url=${encodeURIComponent(url)}&userCountry=${encodeURIComponent(country)}`;
    const res = await fetch(api);
    if (!res.ok) return null;
    const data = await res.json();
    if (!data?.linksByPlatform) return null;
    const entity = data.entitiesByUniqueId?.[data.entityUniqueId];
    const links: Record<string, string> = {};
    for (const [k, v] of Object.entries<any>(data.linksByPlatform)) {
        if (typeof v?.url === "string") links[k] = v.url;
    }
    const entry = {
        title: typeof entity?.title === "string" ? entity.title : undefined,
        artist: typeof entity?.artistName === "string" ? entity.artistName : undefined,
        pageUrl: typeof data.pageUrl === "string" ? data.pageUrl : url,
        links,
    };
    linkCache.set(url, entry);
    return entry;
}

const settings = definePluginSettings({
    servicesSettings: {
        type: OptionType.CUSTOM,
        description: "settings for services",
        default: DEFAULT_SERVICES,
    },
    userCountry: {
        type: OptionType.STRING,
        description: "Country used for lookup (Two letter country code)",
        default: "US",
    },
    includeMetadata: {
        type: OptionType.BOOLEAN,
        description: "Include the track title and artist name as a header.",
        default: true,
    },
    servicesComponent: {
        type: OptionType.COMPONENT,
        description: "Toggle which streaming providers are displayed",
        render: (): Equicord.UiNode => {
            const cfg = getServices();
            return {
                type: "card",
                gap: 6,
                padding: 10,
                bordered: true,
                children: [
                    { type: "heading", title: "Streaming Services", description: "Choose which platforms SongLink includes. Also supports /songlink <url>." },
                    ...Object.entries(PROVIDERS).slice(0, 10).map(([key, info]): Equicord.UiNode => ({
                        type: "switch",
                        id: `sl-${key}`,
                        label: info.name,
                        value: Boolean(cfg[key]?.enabled ?? true),
                        action: `toggle:${key}`,
                    })),
                ],
            };
        },
        onAction: action => {
            if (!action.startsWith("toggle:")) return;
            const key = action.slice("toggle:".length);
            const cfg = getServices();
            const cur = cfg[key] ?? { enabled: true, openInNative: false };
            cfg[key] = { ...cur, enabled: !cur.enabled };
            settings.store.servicesSettings = cfg;
        },
    },
});

definePlugin({
    name: "SongLink",
    description: "Adds streaming service buttons below song links",
    authors: [
        { name: "nin0dev", id: "1395533040914141235" },
        { name: "NassCT", id: "354996937868705793" },
    ],
    tags: ["Media", "Utility"],
    settings,

    stop() {
        linkCache.clear();
        inFlight.clear();
    },

    onBeforeMessageSend(channelId, message) {
        const m = message.content?.trim().match(/^\/songlink\s+(https?:\/\/\S+)$/i);
        if (!m) return;
        const url = m[1];
        fetchSongLink(url)
            .then(info => {
                if (!info) {
                    native.showToast?.("SongLink: could not resolve streaming links.");
                    return;
                }
                const cfg = getServices();
                const parts: string[] = [];
                for (const [key, link] of Object.entries(info.links)) {
                    if (cfg[key]?.enabled === false) continue;
                    const label = PROVIDERS[key]?.name ?? key;
                    parts.push(`[${label}](<${link}>)`);
                }
                const header = settings.store.includeMetadata && info.title
                    ? `**${info.title}**${info.artist ? ` — ${info.artist}` : ""}\n`
                    : "";
                const body = `${header}${parts.slice(0, 6).join(" · ") || info.pageUrl}`;
                return RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: body } });
            })
            .catch(() => native.showToast?.("SongLink: lookup failed."));
        return { cancel: true };
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content !== "string") return;
            const m = MUSIC_URL_RE.exec(msg.content);
            if (!m) return;
            const url = m[0];
            const cached = linkCache.get(url);
            if (!cached) {
                if (!inFlight.has(url)) {
                    inFlight.add(url);
                    fetchSongLink(url).catch(() => {}).finally(() => inFlight.delete(url));
                }
                return;
            }
            const cfg = getServices();
            const links = Object.entries(cached.links)
                .filter(([k]) => cfg[k]?.enabled !== false)
                .slice(0, 6)
                .map(([k, v]) => `[${PROVIDERS[k]?.name ?? k}](${v})`)
                .join(" · ");
            if (!links) return;
            if (!Array.isArray(msg.embeds)) msg.embeds = [];
            msg.embeds.push({
                type: "rich",
                title: settings.store.includeMetadata && cached.title
                    ? `${cached.title}${cached.artist ? ` — ${cached.artist}` : ""}`
                    : "Listen on other platforms",
                description: links,
                url: cached.pageUrl,
            });
            return msg;
        },
    },
});
