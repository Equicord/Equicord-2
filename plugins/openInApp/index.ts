const { definePlugin, messages, native } = equicord;

const RULES: [RegExp, (...m: string[]) => string][] = [
    [/^https?:\/\/open\.spotify\.com\/(track|album|playlist|artist|episode|show)\/([A-Za-z0-9]+)/i, (_full, kind, id) => `spotify:${kind}:${id}`],
    [/^https?:\/\/store\.steampowered\.com\/app\/(\d+)/i, (_full, id) => `steam://store/${id}`],
    [/^https?:\/\/steamcommunity\.com\/(.+)/i, (_full, rest) => `steam://openurl/https://steamcommunity.com/${rest}`],
    [/^https?:\/\/(?:www\.)?tidal\.com\/browse\/(track|album|playlist|artist)\/([A-Za-z0-9-]+)/i, (_full, kind, id) => `tidal://${kind}/${id}`],
    [/^https?:\/\/music\.apple\.com\/(.+)/i, (_full, rest) => `itmss://music.apple.com/${rest}`],
];

function convertToAppUrl(url: string): string | null {
    for (const [re, build] of RULES) {
        const m = url.match(re);
        if (m) return build(...m);
    }
    return null;
}

definePlugin({
    name: "OpenInApp",
    description: "Open links in their respective apps instead of your browser",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Chloe", id: "1084592643784331324" },
    ],

    commands: [
        {
            name: "openapp",
            description: "Convert a Spotify, Steam, Tidal, or Apple Music web URL to its native app URI and open it",
            usage: "/openapp <url>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /openapp <url>");
                    return { cancel: true };
                }
                const appUri = convertToAppUrl(raw);
                if (!appUri) {
                    messages.sendBotMessage(ctx.channelId, `OpenInApp: no native app protocol rule matched "${raw}".`);
                    return { cancel: true };
                }
                native.copyToClipboard?.(appUri);
                native.openExternal?.(appUri);
                messages.sendBotMessage(ctx.channelId, `Opened native URI: ${appUri}`);
                return { cancel: true };
            },
        },
    ],
});
