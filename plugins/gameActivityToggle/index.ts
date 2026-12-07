const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, ui, native } = equicord;

const STORAGE_KEY = "showCurrentGame";

const settings = definePluginSettings({
    oldIcon: {
        type: OptionType.BOOLEAN,
        description: "Use the old icon style before Discord icon redesign",
        default: false,
    },
    location: {
        type: OptionType.SELECT,
        description: "Where to show the game activity toggle button",
        options: [
            { label: "Next to Mute/Deafen", value: "PANEL", default: true },
            { label: "Equicord Toolbox", value: "TOOLBOX" },
        ],
    },
});

let removeSlot: (() => void) | null = null;
let showGameActivity = true;

function applyPresence(): void {
    const st = stores.status();
    const activities = Array.isArray(st?.activities) ? st.activities : [];
    const nextActivities = showGameActivity
        ? activities
        : activities.filter((a: any) => a?.type !== 0);
    gateway.send(3, {
        status: st?.status || "online",
        since: null,
        activities: nextActivities,
        afk: false,
    });
}

function toggleGameActivity(): boolean {
    showGameActivity = !showGameActivity;
    storage.set(STORAGE_KEY, showGameActivity);
    applyPresence();
    native.showToast?.(`Game Activity: ${showGameActivity ? "Enabled" : "Disabled"}`);
    return showGameActivity;
}

function registerUserAreaButton(): void {
    removeSlot?.();
    removeSlot = ui.userArea.add("game-activity-toggle", {
        label: showGameActivity ? "Game: ON" : "Game: OFF",
        tooltip: "Toggle Game Activity",
        location: settings.store.location,
        oldIcon: settings.store.oldIcon,
        enabled: showGameActivity,
        onClick() {
            toggleGameActivity();
            registerUserAreaButton();
        },
    });
}

definePlugin({
    name: "GameActivityToggle",
    description: "Adds a button next to the mic and deafen button to toggle game activity. Right click it to toggle Spotify activity.",
    tags: ["Activity", "Shortcuts"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "RuukuLada", id: "119705748346241027" },
    ],
    settings,

    start() {
        showGameActivity = storage.get<boolean>(STORAGE_KEY, true);
        registerUserAreaButton();
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (showGameActivity || !Array.isArray(d?.activities)) return;
            const filtered = d.activities.filter((a: any) => a?.type !== 0);
            if (filtered.length !== d.activities.length) {
                d.activities = filtered;
                return d;
            }
        },
    },

    commands: [
        {
            name: "gameactivity",
            description: "Toggle showing your current game activity in presence",
            execute(ctx) {
                const arg = ctx.rawArgs.trim().toLowerCase();
                if (arg === "on" || arg === "enable") {
                    showGameActivity = true;
                    storage.set(STORAGE_KEY, true);
                    applyPresence();
                    native.showToast?.("Game Activity: Enabled");
                } else if (arg === "off" || arg === "disable") {
                    showGameActivity = false;
                    storage.set(STORAGE_KEY, false);
                    applyPresence();
                    native.showToast?.("Game Activity: Disabled");
                } else {
                    toggleGameActivity();
                }
                return { cancel: true };
            },
        },
    ],
});
