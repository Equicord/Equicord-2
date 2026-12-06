const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const SteamStatus = {
    Online: "online",
    Away: "away",
    Invisible: "invisible",
    Offline: "offline",
    None: "none",
} as const;

const settings = definePluginSettings({
    onlineStatus: {
        type: OptionType.SELECT,
        description: "Steam status when on Online",
        options: [
            { label: "Online", value: SteamStatus.Online, default: true },
            { label: "Away", value: SteamStatus.Away },
            { label: "Invisible", value: SteamStatus.Invisible },
            { label: "Offline (Disconnect Steam Chat)", value: SteamStatus.Offline },
            { label: "Disabled", value: SteamStatus.None },
        ],
    },
    idleStatus: {
        type: OptionType.SELECT,
        description: "Steam status when on Idle",
        options: [
            { label: "Online", value: SteamStatus.Online },
            { label: "Away", value: SteamStatus.Away, default: true },
            { label: "Invisible", value: SteamStatus.Invisible },
            { label: "Offline (Disconnect Steam Chat)", value: SteamStatus.Offline },
            { label: "Disabled", value: SteamStatus.None },
        ],
    },
    dndStatus: {
        type: OptionType.SELECT,
        description: "Steam status when on Do Not Disturb",
        options: [
            { label: "Online", value: SteamStatus.Online },
            { label: "Away", value: SteamStatus.Away },
            { label: "Invisible", value: SteamStatus.Invisible },
            { label: "Offline (Disconnect Steam Chat)", value: SteamStatus.Offline },
            { label: "Disabled", value: SteamStatus.None, default: true },
        ],
    },
    invisibleStatus: {
        type: OptionType.SELECT,
        description: "Steam status when on Invisible",
        options: [
            { label: "Online", value: SteamStatus.Online },
            { label: "Away", value: SteamStatus.Away },
            { label: "Invisible", value: SteamStatus.Invisible, default: true },
            { label: "Offline (Disconnect Steam Chat)", value: SteamStatus.Offline },
            { label: "Disabled", value: SteamStatus.None },
        ],
    },
    goInvisibleIfActivityIsHidden: {
        type: OptionType.BOOLEAN,
        description: "Always go invisible if hiding game activity on Discord",
        default: false,
    },
});

let lastSynced = "";

definePlugin({
    name: "SteamStatusSync",
    description: "Sync your status to Steam! (Online, Away, Invisible, or Offline.)",
    tags: ["Activity", "Appearance", "Customisation"],
    authors: [{ name: "niko", id: "341377368075796483" }],
    settings,

    stop() {
        lastSynced = "";
    },

    gatewaySend: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            const st = typeof d?.status === "string" ? d.status : "";
            let mapped = "";
            if (st === "online") mapped = String(settings.store.onlineStatus);
            else if (st === "idle") mapped = String(settings.store.idleStatus);
            else if (st === "dnd") mapped = String(settings.store.dndStatus);
            else if (st === "invisible") mapped = String(settings.store.invisibleStatus);
            if (!mapped || mapped === SteamStatus.None || mapped === lastSynced) return;
            lastSynced = mapped;
            native.openExternal?.(`steam://friends/status/${mapped}`);
        },
    },
});
