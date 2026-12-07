const { OptionType, definePlugin, definePluginSettings, gateway, stores, messages, RestAPI } = equicord;

const DISCORD_APP_ID = "1108588077900898414";
const LASTFM_PLACEHOLDER_IMAGE_HASH = "2a96cbd8b46e442fc41c2b86b821562f";
const CACHE_TTL_MS = 15 * 60 * 1000;
const YOUTUBE_RE = /^((?:https?:)?\/\/)?((?:www|m)\.)?((?:youtube(?:-nocookie)?\.com|youtu\.be))(\/(?:[\w-]+\?v=|embed\/|live\/|v\/)?)([\w-]+)(\S+)?$/;

const NameFormat = {
    StatusName: "status-name",
    ServiceName: "service-name",
    ArtistFirst: "artist-first",
    SongFirst: "song-first",
    ArtistOnly: "artist",
    SongOnly: "song",
    AlbumName: "album",
} as const;

interface TrackData {
    name: string;
    album: string;
    artist: string;
    trackURL?: string;
    artistURL?: string;
    albumURL?: string;
    imageURL?: string;
    serviceName?: string;
}

class TtlCache<T> {
    private map = new Map<string, { value: T; expiresAt: number }>();

    constructor(private ttlMs: number) {}

    get(key: string): T | undefined {
        const entry = this.map.get(key);
        if (!entry) return undefined;
        if (Date.now() > entry.expiresAt) {
            this.map.delete(key);
            return undefined;
        }
        return entry.value;
    }

    has(key: string): boolean {
        return this.get(key) !== undefined;
    }

    set(key: string, value: T): void {
        this.map.set(key, { value, expiresAt: Date.now() + this.ttlMs });
    }

    clear(): void {
        this.map.clear();
    }
}

const coverArtCache = new TtlCache<string>(CACHE_TTL_MS);
const metadataCache = new TtlCache<Partial<TrackData> | null>(CACHE_TTL_MS);
const assetCache = new TtlCache<string>(60 * 60 * 1000);

function invalidateListenBrainzCache(): void {
    coverArtCache.clear();
    metadataCache.clear();
}

const settings = definePluginSettings({
    scrobblerBackend: {
        description: "The scrobbler backend to use.",
        type: OptionType.SELECT,
        options: [
            { label: "Last.FM", value: "lastfm", default: true },
            { label: "ListenBrainz", value: "listenbrainz" },
            { label: "ListenBrainz Compatible (self-hosted)", value: "listenbrainz-compatible" },
        ],
    },
    instanceBaseURL: {
        description: "The base url of your ListenBrainz instance.",
        type: OptionType.STRING,
        default: "",
        onChange: invalidateListenBrainzCache,
    },
    instanceAPIBaseUrl: {
        description: "The base url of your ListenBrainz API.",
        type: OptionType.STRING,
        default: "",
        onChange: invalidateListenBrainzCache,
    },
    apiKey: { description: "Last.fm API key. A Last.fm Pro account is required", type: OptionType.STRING, default: "" },
    username: { description: "Username", type: OptionType.STRING, default: "" },
    shareUsername: { description: "Show link to scrobbler profile", type: OptionType.BOOLEAN, default: false },
    clickableLinks: { description: "Make track, artist and album names clickable links", type: OptionType.BOOLEAN, default: true },
    hideWithSpotify: { description: "Hide presence if Spotify is running", type: OptionType.BOOLEAN, default: true },
    hideWithActivity: { description: "Hide presence if you have any other presence", type: OptionType.BOOLEAN, default: false },
    statusName: { description: "Custom status text. You can use the following variables: {artist} | {album} | {title}", type: OptionType.STRING, default: "some music" },
    statusDisplayType: {
        description: "Show the track / artist name in the member list",
        type: OptionType.SELECT,
        options: [
            { label: "Don't show (shows generic listening message)", value: "off" },
            { label: "Show artist name", value: "artist", default: true },
            { label: "Show track name", value: "track" },
        ],
    },
    nameFormat: {
        description: "Show name of song and artist in status name",
        type: OptionType.SELECT,
        options: [
            { label: "Use custom status name", value: NameFormat.StatusName, default: true },
            { label: "Use music service name (falls back to custom status text)", value: NameFormat.ServiceName },
            { label: "Use format 'artist - song'", value: NameFormat.ArtistFirst },
            { label: "Use format 'song - artist'", value: NameFormat.SongFirst },
            { label: "Use artist name only", value: NameFormat.ArtistOnly },
            { label: "Use song name only", value: NameFormat.SongOnly },
            { label: "Use album name (falls back to custom status text if song has no album)", value: NameFormat.AlbumName },
        ],
    },
    useListeningStatus: { description: 'Show "Listening to" status instead of "Playing"', type: OptionType.BOOLEAN, default: false },
    missingArt: {
        description: "When album or album art is missing",
        type: OptionType.SELECT,
        options: [
            { label: "Use large scrobbler logo", value: "logo", default: true },
            { label: "Use generic placeholder", value: "placeholder" },
        ],
    },
    showLogo: { description: "Show the scrobbler service logo by the album cover", type: OptionType.BOOLEAN, default: true },
    showAlbumCover: { description: "Show album cover. Disabling this will display a placeholder. Useful if your music has inappropriate art", type: OptionType.BOOLEAN, default: true },
});

let unusableUserApiKey: string | null = null;
let updateInterval: number | undefined;
let manualOverride: TrackData | null = null;
let lastSentSignature = "";
let running = false;

function hasInvalidCustomInstance(): boolean {
    return settings.store.scrobblerBackend === "listenbrainz-compatible"
        && (!settings.store.instanceAPIBaseUrl.trim() || !settings.store.instanceBaseURL.trim());
}

function decodeHtml(text: string): string {
    return text.replace(/&(?:quot|amp|lt|gt|apos|#39|#34);/g, token => ({
        "&quot;": '"',
        "&amp;": "&",
        "&lt;": "<",
        "&gt;": ">",
        "&apos;": "'",
        "&#39;": "'",
        "&#34;": '"',
    })[token] ?? token);
}

async function fetchLastFmScrape(username: string): Promise<TrackData | null> {
    const res = await fetch(`https://www.last.fm/user/${encodeURIComponent(username)}`);
    if (!res.ok) return null;
    const html = await res.text();
    const rowIdx = html.indexOf("chartlist-row--now-scrobbling");
    if (rowIdx === -1) return null;
    const chunk = html.slice(rowIdx, rowIdx + 4000);

    const nameMatch = /class="[^"]*chartlist-name[^"]*"[\s\S]*?<a[^>]*href="([^"]+)"[^>]*title="([^"]+)"/i.exec(chunk);
    const artistMatch = /class="[^"]*chartlist-artist[^"]*"[\s\S]*?<a[^>]*href="([^"]+)"[^>]*title="([^"]+)"/i.exec(chunk);
    if (!nameMatch || !artistMatch) return null;

    const coverMatch = /class="[^"]*cover-art[^"]*"[^>]*href="([^"]+)"[\s\S]*?<img[^>]*src="([^"]+)"[^>]*alt="([^"]*)"/i.exec(chunk);
    let imageURL = coverMatch?.[2];
    if (imageURL) {
        try {
            const parsed = new URL(imageURL);
            const filename = parsed.pathname.split("/").at(-1);
            if (filename) {
                parsed.pathname = `/i/u/174s/${filename}`;
                imageURL = parsed.toString();
            }
        } catch {
            // Keep original image URL.
        }
    }

    return {
        name: decodeHtml(nameMatch[2]),
        artist: decodeHtml(artistMatch[2]),
        album: decodeHtml(coverMatch?.[3] ?? ""),
        trackURL: new URL(nameMatch[1], "https://www.last.fm").toString(),
        artistURL: new URL(artistMatch[1], "https://www.last.fm").toString(),
        albumURL: coverMatch?.[1] ? new URL(coverMatch[1], "https://www.last.fm").toString() : undefined,
        imageURL,
    };
}

async function fetchLastFmTrack(): Promise<TrackData | null> {
    const username = settings.store.username.trim();
    const apiKey = settings.store.apiKey.trim();
    try {
        if (apiKey && apiKey !== unusableUserApiKey) {
            const params = new URLSearchParams({
                method: "user.getrecenttracks",
                api_key: apiKey,
                user: username,
                limit: "1",
                format: "json",
            });
            const res = await fetch(`https://ws.audioscrobbler.com/2.0/?${params}`);
            if (res.status === 429) {
                unusableUserApiKey = apiKey;
            } else if (res.status === 403) {
                const errJson = await res.json<{ error?: number }>().catch(() => null);
                if (errJson?.error !== 17) unusableUserApiKey = apiKey;
                else return null;
            } else if (res.ok) {
                const json = await res.json<any>();
                if (json?.error) return null;
                const track = json?.recenttracks?.track?.[0];
                if (!track?.["@attr"]?.nowplaying) return null;
                const artist = String(track.artist?.["#text"] || "Unknown");
                const album = String(track.album?.["#text"] || "");
                return {
                    name: String(track.name || "Unknown"),
                    album,
                    artist,
                    trackURL: track.url,
                    artistURL: artist ? `https://www.last.fm/music/${encodeURIComponent(artist)}` : undefined,
                    albumURL: album ? `https://www.last.fm/music/${encodeURIComponent(artist)}/${encodeURIComponent(album)}` : undefined,
                    imageURL: track.image?.find((x: any) => x?.size === "large")?.["#text"] || undefined,
                };
            }
        }
        return await fetchLastFmScrape(username);
    } catch {
        return null;
    }
}

function lbBaseUrl(path: string): string {
    const base = settings.store.scrobblerBackend === "listenbrainz-compatible"
        ? settings.store.instanceBaseURL.trim().replace(/\/+$/, "")
        : "https://listenbrainz.org";
    return `${base}${path}`;
}

function lbApiUrl(path: string): string {
    const base = settings.store.scrobblerBackend === "listenbrainz-compatible"
        ? settings.store.instanceAPIBaseUrl.trim().replace(/\/+$/, "")
        : "https://api.listenbrainz.org";
    return `${base}${path}`;
}

function fallbackYoutubeThumb(originUrl?: string): string | undefined {
    if (!originUrl) return undefined;
    const m = originUrl.match(YOUTUBE_RE);
    return m ? `https://i.ytimg.com/vi/${m[5]}/maxresdefault.jpg` : undefined;
}

async function fetchCoverArtArchive(id: string, path: string): Promise<string | undefined> {
    const cached = coverArtCache.get(id);
    if (cached) return cached;
    const res = await fetch(`https://coverartarchive.org${path}`);
    if (!res.ok) return undefined;
    const json = await res.json<{ images?: Array<{ thumbnails?: { large?: string } }> }>();
    const url = json?.images?.[0]?.thumbnails?.large;
    if (url) coverArtCache.set(id, url);
    return url;
}

async function fetchCoverArt(releaseMbid?: string, releaseGroupMbid?: string, originUrl?: string): Promise<string | undefined> {
    return (
        (releaseMbid ? await fetchCoverArtArchive(releaseMbid, `/release/${releaseMbid}`).catch(() => undefined) : undefined)
        || (releaseGroupMbid ? await fetchCoverArtArchive(releaseGroupMbid, `/release-group/${releaseGroupMbid}`).catch(() => undefined) : undefined)
        || fallbackYoutubeThumb(originUrl)
    );
}

async function fetchListenBrainzTrack(): Promise<TrackData | null> {
    const username = settings.store.username.trim();
    try {
        const res = await fetch(lbApiUrl(`/1/user/${encodeURIComponent(username)}/playing-now`));
        if (!res.ok) return null;
        const json = await res.json<any>();
        const data = json?.payload?.listens?.[0];
        if (!data?.playing_now || !data?.track_metadata) return null;

        const { track_name, artist_name, release_name, additional_info } = data.track_metadata;
        let extra: Partial<TrackData> = {};

        if (additional_info?.recording_mbid) {
            const { release_group_mbid, release_mbid, recording_mbid, artist_mbids, origin_url } = additional_info;
            extra = {
                imageURL: await fetchCoverArt(release_mbid, release_group_mbid, origin_url),
                trackURL: lbBaseUrl(`/track/${recording_mbid}`),
                albumURL: release_mbid
                    ? lbBaseUrl(`/release/${release_mbid}`)
                    : release_group_mbid
                        ? lbBaseUrl(`/release-group/${release_group_mbid}`)
                        : undefined,
                artistURL: Array.isArray(artist_mbids) && artist_mbids.length ? lbBaseUrl(`/artist/${artist_mbids[0]}`) : undefined,
            };
        } else {
            const key = `${artist_name}|${track_name}|${release_name || ""}`;
            if (metadataCache.has(key)) {
                extra = metadataCache.get(key) ?? {};
            } else {
                const fallback: Partial<TrackData> = additional_info?.origin_url
                    ? { imageURL: fallbackYoutubeThumb(additional_info.origin_url) }
                    : {};
                metadataCache.set(key, fallback);
                extra = fallback;
            }
        }

        return {
            name: String(track_name || "Unknown"),
            artist: String(artist_name || "Unknown"),
            album: String(release_name || extra.album || "Unknown"),
            serviceName: additional_info?.music_service_name || additional_info?.submission_client,
            ...extra,
        };
    } catch {
        return null;
    }
}

async function resolveExternalAsset(url: string): Promise<string | undefined> {
    if (!url.startsWith("https://")) return url;
    const cached = assetCache.get(url);
    if (cached) return cached;
    try {
        const res = await RestAPI.post<Array<{ external_asset_path?: string }>>({
            url: `/applications/${DISCORD_APP_ID}/external-assets`,
            body: { urls: [url] },
        });
        const path = Array.isArray(res?.body) ? res.body[0]?.external_asset_path : undefined;
        if (path) {
            const key = `mp:${path}`;
            assetCache.set(url, key);
            return key;
        }
    } catch {
        // Fallback when external-assets cannot proxy the URL.
    }
    return undefined;
}

function formatStatusName(track: TrackData): string {
    const customTemplate = () => (settings.store.statusName || "some music")
        .replaceAll("{artist}", track.artist || "")
        .replaceAll("{album}", track.album || "")
        .replaceAll("{title}", track.name || "");

    switch (settings.store.nameFormat) {
        case NameFormat.ArtistFirst:
            return `${track.artist} - ${track.name}`;
        case NameFormat.SongFirst:
            return `${track.name} - ${track.artist}`;
        case NameFormat.ArtistOnly:
            return track.artist;
        case NameFormat.SongOnly:
            return track.name;
        case NameFormat.AlbumName:
            return track.album || customTemplate();
        case NameFormat.ServiceName:
            return track.serviceName || customTemplate();
        default:
            return customTemplate();
    }
}

function getLargeImage(track: TrackData): string | undefined {
    if (settings.store.showAlbumCover && track.imageURL && !track.imageURL.includes(LASTFM_PLACEHOLDER_IMAGE_HASH)) {
        return track.imageURL;
    }
    if (settings.store.missingArt === "placeholder") {
        return "placeholder";
    }
    return undefined;
}

async function buildActivity(track: TrackData): Promise<Record<string, any>> {
    const isLastFm = settings.store.scrobblerBackend === "lastfm";
    const scrobblerId = isLastFm ? "lastfm" : "listenbrainz";
    const scrobblerName = isLastFm ? "Last.FM" : "ListenBrainz";
    const username = settings.store.username.trim();
    const userUrl = isLastFm
        ? `https://www.last.fm/user/${encodeURIComponent(username)}`
        : lbBaseUrl(`/user/${encodeURIComponent(username)}`);

    const rawLarge = getLargeImage(track);
    const largeImageKey = rawLarge ? await resolveExternalAsset(rawLarge) : undefined;
    const assets: Record<string, any> = largeImageKey
        ? {
            large_image: largeImageKey,
            large_text: track.album || undefined,
            ...(settings.store.showLogo ? { small_text: scrobblerId } : {}),
        }
        : {
            large_text: track.album || undefined,
        };

    const buttons: Array<{ label: string; url: string }> = [];
    if (settings.store.shareUsername && username) {
        buttons.push({ label: `${scrobblerName} Profile`, url: userUrl });
    }

    const displayTypeMap: Record<string, number> = { off: 0, artist: 1, track: 2 };
    const activity: Record<string, any> = {
        application_id: DISCORD_APP_ID,
        name: formatStatusName(track),
        details: track.name,
        state: track.artist,
        status_display_type: displayTypeMap[settings.store.statusDisplayType] ?? 1,
        assets,
        type: settings.store.useListeningStatus ? 2 : 0,
        flags: 1,
    };

    if (buttons.length) {
        activity.buttons = buttons.map(b => b.label);
        activity.metadata = { button_urls: buttons.map(b => b.url) };
    }

    if (settings.store.clickableLinks) {
        if (track.trackURL) activity.details_url = track.trackURL;
        if (track.artistURL) activity.state_url = track.artistURL;
        if (track.album && track.albumURL) activity.assets.large_url = track.albumURL;
    }

    return activity;
}

function pushPresence(activity: Record<string, any> | null, force = false): void {
    const sig = JSON.stringify(activity);
    if (!force && sig === lastSentSignature) return;
    lastSentSignature = sig;

    const st = stores.status();
    const existing = Array.isArray(st?.activities)
        ? st.activities.filter(a => a?.application_id !== DISCORD_APP_ID)
        : [];
    gateway.send(3, {
        status: st?.status || "online",
        since: null,
        activities: activity ? [...existing, activity] : existing,
        afk: false,
    });
}

async function updatePresence(): Promise<void> {
    if (!running) return;
    if (manualOverride) {
        pushPresence(await buildActivity(manualOverride));
        return;
    }
    if (!settings.store.username.trim() || hasInvalidCustomInstance()) return;

    const existing = Array.isArray(stores.status()?.activities) ? stores.status()!.activities : [];
    if (settings.store.hideWithActivity && existing.some(a => a?.application_id !== DISCORD_APP_ID && a?.type !== 4)) {
        pushPresence(null);
        return;
    }
    if (settings.store.hideWithSpotify && existing.some(a => a?.type === 2 && a?.application_id !== DISCORD_APP_ID)) {
        pushPresence(null);
        return;
    }

    const track = settings.store.scrobblerBackend === "lastfm"
        ? await fetchLastFmTrack()
        : await fetchListenBrainzTrack();
    if (!running) return;
    pushPresence(track ? await buildActivity(track) : null);
}

definePlugin({
    name: "MusicRichPresence",
    description: "Rich Presence for Last.FM/Listenbrainz",
    tags: ["Activity", "Media"],
    authors: [
        { name: "rini", id: "0" },
        { name: "V", id: "343383572805058560" },
        { name: "angelcube", id: "958505257288208446" },
        { name: "RuiNtD", id: "157917665162297344" },
        { name: "blahaj.zip", id: "683954422241427471" },
        { name: "archer_uwu", id: "160068695383736320" },
    ],
    settings,

    start() {
        running = true;
        lastSentSignature = "";
        void updatePresence();
        updateInterval = setInterval(() => {
            void updatePresence();
        }, 16000);
    },

    stop() {
        running = false;
        if (updateInterval !== undefined) {
            clearInterval(updateInterval);
            updateInterval = undefined;
        }
        if (lastSentSignature && lastSentSignature !== "null") {
            pushPresence(null, true);
        }
        manualOverride = null;
        lastSentSignature = "";
        unusableUserApiKey = null;
        invalidateListenBrainzCache();
        assetCache.clear();
    },

    commands: [
        {
            name: "nowplaying",
            description: "Push a custom MusicRichPresence track to your Discord presence (artist | title [| album]) or 'clear'",
            usage: "/nowplaying <artist> | <title> [| <album>] | clear",
            execute(ctx) {
                if (ctx.rawArgs.trim().toLowerCase() === "clear") {
                    manualOverride = null;
                    pushPresence(null, true);
                    messages.sendBotMessage(ctx.channelId, "MusicRichPresence manual override cleared.");
                    return { cancel: true };
                }
                const [artist, title, album = ""] = ctx.rawArgs.split("|").map(s => s.trim());
                if (!artist || !title) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /nowplaying <artist> | <title> [| <album>]");
                    return { cancel: true };
                }
                manualOverride = { artist, name: title, album };
                void buildActivity(manualOverride).then(act => pushPresence(act, true));
                messages.sendBotMessage(ctx.channelId, `MusicRichPresence updated: ${artist} — ${title}`);
                return { cancel: true };
            },
        },
    ],
});
