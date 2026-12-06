const { OptionType, definePlugin, definePluginSettings, gateway, stores, messages } = equicord;

const NameFormat = {
    StatusName: "status-name",
    ServiceName: "service-name",
    ArtistFirst: "artist-first",
    SongFirst: "song-first",
    ArtistOnly: "artist-only",
    SongOnly: "song-only",
    AlbumName: "album-name",
} as const;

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
    instanceBaseURL: { description: "The base url of your ListenBrainz instance.", type: OptionType.STRING, default: "" },
    instanceAPIBaseUrl: { description: "The base url of your ListenBrainz API.", type: OptionType.STRING, default: "" },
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

function buildActivity(artist: string, title: string, album = ""): Record<string, any> {
    const custom = (settings.store.statusName || "some music")
        .replaceAll("{artist}", artist)
        .replaceAll("{title}", title)
        .replaceAll("{album}", album);
    return {
        name: custom,
        type: settings.store.useListeningStatus ? 2 : 0,
        details: title,
        state: `by ${artist}`,
    };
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

    commands: [
        {
            name: "nowplaying",
            description: "Push a custom MusicRichPresence track to your Discord presence (artist | title)",
            usage: "/nowplaying <artist> | <title>",
            execute(ctx) {
                const [artist, title] = ctx.rawArgs.split("|").map(s => s.trim());
                if (!artist || !title) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /nowplaying <artist> | <title>");
                    return { cancel: true };
                }
                const st = stores.status();
                gateway.send(3, {
                    status: st?.status || "online",
                    since: null,
                    activities: [buildActivity(artist, title)],
                    afk: false,
                });
                messages.sendBotMessage(ctx.channelId, `MusicRichPresence updated: ${artist} — ${title}`);
                return { cancel: true };
            },
        },
    ],
});
