const { OptionType, definePlugin, definePluginSettings, storage, files, native } = equicord;

const STORAGE_KEY = "favoriteGifs";

const settings = definePluginSettings({
    showToolboxButton: {
        description: "Show 'Save Favorite GIFs' button in Equicord Toolbox (Requires Reload)",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

function loadGifs(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string") : [];
}

function addGifs(urls: string[]): void {
    const set = new Set(loadGifs());
    let changed = false;
    for (const u of urls) {
        if (!set.has(u)) {
            set.add(u);
            changed = true;
        }
    }
    if (changed) storage.set(STORAGE_KEY, [...set]);
}

definePlugin({
    name: "SaveFavoriteGIFs",
    description: "Export favorited GIF urls",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Emotes", "Utility"],
    settings,

    onBeforeRestRequest(req) {
        // Observe Discord frecency/favorite GIF settings writes when present in JSON.
        if (req.method === "PATCH" && req.url.includes("/users/@me/settings-proto") && req.body) {
            const raw = JSON.stringify(req.body);
            const matches = raw.match(/https?:\/\/[^"\s\\]+\.(?:gif|mp4|webp)(?:\?[^"\s\\]*)?/gi);
            if (matches && matches.length > 0) addGifs(matches);
        }
    },

    onBeforeMessageSend(_channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;

        const addMatch = raw.match(/^\/savegifs\s+add\s+(https?:\/\/\S+)$/i);
        if (addMatch) {
            addGifs([addMatch[1]]);
            native.showToast?.(`Saved GIF (${loadGifs().length} total).`);
            return { cancel: true };
        }

        if (/^\/savegifs(?:\s+export)?$/i.test(raw)) {
            const list = loadGifs();
            const content = JSON.stringify(list, null, 2);
            files
                .saveJson("favorite-gifs.json", content)
                .then(saved => {
                    if (saved) native.showToast?.(`Exported ${list.length} favorite GIF(s).`);
                })
                .catch(() => {});
            return { cancel: true };
        }
    },
});
