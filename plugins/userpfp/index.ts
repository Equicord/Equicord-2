const { OptionType, definePlugin, definePluginSettings, dataStore, messages, stores, ui, native } = equicord;

const DEFAULT_DB_URL = "https://userpfp.github.io/UserPFP/source/data.json";
const CUSTOM_KEY = "vencord-custom-avatars";
const CACHE_KEY = "userpfp-remote-cache";

const settings = definePluginSettings({
    overrideServerAvatars: {
        type: OptionType.BOOLEAN,
        description: "Override server avatars with custom avatars or the default user avatar if no custom avatar is set.",
        default: true,
    },
    preferNitro: {
        description: "Which avatar to use if both default animated (Nitro) pfp and UserPFP avatars are present",
        type: OptionType.SELECT,
        options: [
            { label: "UserPFP", value: false },
            { label: "Nitro", value: true, default: true },
        ],
    },
    databaseSource: {
        description: "URL to load database from",
        type: OptionType.STRING,
        default: DEFAULT_DB_URL,
        hidden: true,
    },
});

let remoteAvatars: Record<string, string> = {};
let customAvatars: Record<string, string> = {};
let removeProfileSection: (() => void) | null = null;

function resolveAvatar(userId: string): string | null {
    const discordAvatar = stores.user(userId)?.avatar;
    if (settings.store.preferNitro && typeof discordAvatar === "string" && discordAvatar.startsWith("a_")) {
        return `https://cdn.discordapp.com/avatars/${userId}/${discordAvatar}.gif`;
    }
    if (customAvatars[userId]) return customAvatars[userId];
    if (remoteAvatars[userId]) return remoteAvatars[userId];
    return null;
}

async function initData(): Promise<void> {
    const savedCustom = await dataStore.get<Record<string, string>>(CUSTOM_KEY);
    if (savedCustom && typeof savedCustom === "object") customAvatars = { ...savedCustom };
    const savedRemote = await dataStore.get<Record<string, string>>(CACHE_KEY);
    if (savedRemote && typeof savedRemote === "object") remoteAvatars = { ...savedRemote };

    const url = settings.store.databaseSource || DEFAULT_DB_URL;
    try {
        const res = await fetch(url);
        if (res.ok) {
            const parsed = await res.json<{ avatars?: Record<string, string>; }>();
            if (parsed?.avatars && typeof parsed.avatars === "object") {
                remoteAvatars = parsed.avatars;
                await dataStore.set(CACHE_KEY, remoteAvatars);
            }
        }
    } catch {
        // Offline / unreachable: keep cached avatars.
    }
}

definePlugin({
    name: "UserPFP",
    description: "Allows you to set local static or animated avatars for yourself and other users",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [
        { name: "Nexpid", id: "853550207039832084" },
        { name: "thororen", id: "848339671629299742" },
        { name: "soap phia", id: "1012095822957133976" },
        { name: "sketchmyname", id: "1412164910443663491" },
    ],
    settings,

    start() {
        removeProfileSection = ui.profileSections.add("userpfp-avatar", {
            icon: "icons/UserCircle.svg",
            label: "UserPFP Avatar",
            overrideServerAvatars: settings.store.overrideServerAvatars,
            preferNitro: settings.store.preferNitro,
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                if (!targetId) {
                    native.showToast?.("UserPFP: no user selected.", "warning");
                    return;
                }
                const user = stores.user(targetId);
                const displayName = user?.global_name || user?.username || targetId;
                const url = resolveAvatar(targetId);
                if (url) {
                    const source = url === customAvatars[targetId] ? "Custom (local)"
                        : url === remoteAvatars[targetId] ? "UserPFP Database"
                        : "Discord";
                    ui.modals.confirm({
                        title: `UserPFP — ${displayName}`,
                        body: `Source: ${source}\nURL: ${url}`,
                        confirmText: "Copy & Open Avatar",
                        onConfirm() {
                            native.copyToClipboard?.(url);
                            if (/^https?:\/\//i.test(url)) native.openExternal?.(url);
                            native.showToast?.(`UserPFP: copied avatar URL for ${displayName}.`, "success");
                        },
                    });
                    return;
                }
                const clip = (native.readClipboard?.() || "").trim();
                if (/^https?:\/\/\S+/.test(clip)) {
                    ui.modals.confirm({
                        title: `Set UserPFP — ${displayName}`,
                        body: `No UserPFP avatar found for ${displayName}.\n\nSet clipboard URL as local custom avatar?\n${clip}`,
                        confirmText: "Set Custom Avatar",
                        onConfirm() {
                            customAvatars[targetId] = clip;
                            void dataStore.set(CUSTOM_KEY, customAvatars);
                            native.showToast?.(`UserPFP: set custom avatar for ${displayName}.`, "success");
                        },
                    });
                    return;
                }
                native.showToast?.(`No UserPFP avatar found for ${displayName}. Use /userpfp ${targetId} <url>.`, "info");
            },
        });
        void initData().then(() => {
            ui.profileSections.update("userpfp-avatar", {
                tooltip: `Lookup available · ${Object.keys(remoteAvatars).length} database avatars`,
            });
        });
    },

    stop() {
        removeProfileSection?.();
        removeProfileSection = null;
    },

    commands: [
        {
            name: "userpfp",
            description: "Get or set a local UserPFP avatar URL for a user",
            usage: "/userpfp [userId] [url|clear]",
            execute(ctx) {
                const targetId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const action = ctx.args[1];
                if (!targetId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /userpfp <userId> [url|clear]");
                    return { cancel: true };
                }
                if (action === "clear") {
                    delete customAvatars[targetId];
                    void dataStore.set(CUSTOM_KEY, customAvatars);
                    messages.sendBotMessage(ctx.channelId, `Cleared custom avatar for ${targetId}.`);
                } else if (action) {
                    customAvatars[targetId] = action;
                    void dataStore.set(CUSTOM_KEY, customAvatars);
                    messages.sendBotMessage(ctx.channelId, `Set custom avatar for ${targetId}: ${action}`);
                } else {
                    const url = resolveAvatar(targetId);
                    messages.sendBotMessage(
                        ctx.channelId,
                        url ? `UserPFP avatar for ${targetId}: ${url}` : `No UserPFP avatar set for ${targetId}.`,
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
