const { OptionType, definePlugin, definePluginSettings, storage, ui, stores, native } = equicord;

const SONGS_KEY = "songs";
const SONG_LIMIT = 6;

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
                storage.set(SONGS_KEY, list.slice(-SONG_LIMIT));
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
        removeSection = ui.profileSections.add("song-spotlight", {
            icon: "icons/Music.svg",
            label: "Song Spotlight",
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                const user = targetId ? stores.user(targetId) : undefined;
                const displayName = user?.global_name || user?.username || "Profile";
                const presence = targetId ? stores.presence(targetId) : undefined;
                const activities: any[] = Array.isArray(presence?.activities) ? presence.activities : [];
                const spotify = activities.find(a => a?.name === "Spotify" || a?.type === 2);

                const rawSongs = storage.get<string[]>(SONGS_KEY, []);
                const ownProfile = targetId === stores.me()?.id;
                const songs = ownProfile && Array.isArray(rawSongs) ? rawSongs.filter(Boolean) : [];
                ui.profileSections.update("song-spotlight", { tooltip: "View spotlight tracks" });
                const limit = Math.max(1, Number(settings.store.profileSongsLimit) || 3);

                if (!songs.length && !spotify) {
                    if (!ownProfile) {
                        native.showToast?.("No track is available for this profile.", "info");
                        return;
                    }
                    const clip = (native.readClipboard?.() || "").trim();
                    if (/^https:\/\/\S+/.test(clip)) {
                        ui.modals.confirm({
                            title: "Song Spotlight",
                            body: `No spotlight songs saved yet.\n\nAdd clipboard link to Song Spotlight?\n${clip}`,
                            confirmText: "Add Song",
                            onConfirm() {
                                storage.set(SONGS_KEY, [clip]);
                                native.showToast?.("SongSpotlight: added song from clipboard.", "success");
                            },
                        });
                    } else {
                        native.showToast?.("SongSpotlight: no spotlight songs saved yet. Add links in plugin settings.", "info");
                    }
                    return;
                }

                const lines: string[] = [];
                if (spotify) {
                    const track = [spotify.details, spotify.state].filter(Boolean).join(" — ");
                    lines.push(`Now Playing (${spotify.name || "Listening"}): ${track || "Active track"}`);
                    if (songs.length) lines.push("");
                }
                if (songs.length) {
                    lines.push(`Saved Spotlight Songs (${songs.length}):`);
                    for (const s of songs.slice(0, settings.store.collapseSongList ? SONG_LIMIT : limit)) {
                        lines.push(`• ${s}`);
                    }
                    if (!settings.store.collapseSongList && songs.length > limit) {
                        lines.push(`… and ${songs.length - limit} more saved.`);
                    }
                }
                const firstUrl = songs[0];
                ui.modals.confirm({
                    title: `Song Spotlight — ${displayName}`,
                    body: lines.join("\n"),
                    confirmText: firstUrl ? "Open First Song" : "Copy Track Info",
                    onConfirm() {
                        if (firstUrl) {
                            native.copyToClipboard?.(firstUrl);
                            if (/^https?:\/\//i.test(firstUrl)) native.openExternal?.(firstUrl);
                            native.showToast?.("SongSpotlight: opened & copied spotlight song.", "success");
                        } else if (spotify) {
                            const track = [spotify.details, spotify.state].filter(Boolean).join(" — ");
                            native.copyToClipboard?.(track || spotify.name || "Spotify");
                            native.showToast?.("SongSpotlight: copied currently playing track.", "success");
                        }
                    },
                });
            },
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },
});
