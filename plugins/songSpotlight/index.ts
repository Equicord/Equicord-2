const { OptionType, definePlugin, definePluginSettings, storage, ui } = equicord;

const SONGS_KEY = "songs";

const settings = definePluginSettings({
    collapseSongList: {
        type: OptionType.BOOLEAN,
        description: "Collapses the song list on user profiles to a button which opens a separate menu",
        default: false,
    },
    profileSongsLimit: {
        type: OptionType.SLIDER,
        description: "How many songs are shown when initially clicking on a user",
        default: 3,
        markers: [1, 2, 3],
    },
    previewVolume: {
        type: OptionType.SLIDER,
        description: "Volume of song previews when played",
        markers: [0, 25, 50, 100],
        default: 100,
    },
    manager: {
        type: OptionType.COMPONENT,
        description: "Manage Song Spotlight tracks",
        render(): Equicord.UiNode {
            const songs = storage.get<string[]>(SONGS_KEY, []);
            return {
                type: "stack",
                children: [
                    { type: "text", text: `Spotlight songs saved: ${Array.isArray(songs) ? songs.length : 0}`, size: 12, color: "muted" },
                    {
                        type: "input",
                        id: "ss-add-url",
                        value: "",
                        placeholder: "Paste Spotify / Apple Music / SoundCloud link and press enter",
                        action: "add-song",
                    },
                    { type: "button", id: "ss-clear", label: "Clear Spotlight Songs", variant: "danger", action: "clear" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "add-song" && value?.trim()) {
                const cur = storage.get<string[]>(SONGS_KEY, []);
                const list = Array.isArray(cur) ? cur : [];
                list.push(value.trim());
                storage.set(SONGS_KEY, list.slice(-10));
            } else if (action === "clear") {
                storage.set(SONGS_KEY, []);
            }
        },
    },
});

let removeSection: (() => void) | null = null;

definePlugin({
    name: "SongSpotlight",
    description: "Show off songs on your profile",
    tags: ["Appearance", "Media"],
    authors: [{ name: "Nexpid", id: "853550207039832084" }],
    settings,

    start() {
        removeSection = ui.profileSections.add("song-spotlight", { label: "Song Spotlight" });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },
});
