const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, ui, RestAPI } = equicord;

const STORAGE_KEY = "showCurrentGame";
const BUTTON_ID = "game-activity-toggle";

const settings = definePluginSettings({
    oldIcon: {
        type: OptionType.BOOLEAN,
        description: "Use the old icon style before Discord icon redesign",
        default: false,
        onChange: refreshButton,
    },
    location: {
        type: OptionType.SELECT,
        description: "Where to show the game activity toggle button",
        options: [
            { label: "Next to Mute/Deafen", value: "PANEL", default: true },
            { label: "Equicord Toolbox", value: "TOOLBOX" },
        ],
        onChange: registerButton,
    },
});

let started = false;
let removeSlot: (() => void) | undefined;
let showGameActivity = true;
let lastPresence: Record<string, any> | undefined;
let injectedPresence: string | undefined;

function filterGames(activities: any[]) {
    return showGameActivity ? activities : activities.filter(activity => activity?.type !== 0);
}

function applyPresence() {
    const cached = stores.status();
    const presence = lastPresence ?? { status: cached?.status || "online", since: null, activities: cached?.activities ?? [], afk: false };
    const data = { ...presence, activities: filterGames(presence.activities) };
    injectedPresence = JSON.stringify(data);
    gateway.send(3, data);
}

function currentSlot() {
    return settings.store.location === "TOOLBOX" ? ui.headerBar : ui.userArea;
}

function buttonState() {
    return {
        icon: settings.store.oldIcon ? "icons/Joystick.svg" : "icons/GameController.svg",
        tooltip: showGameActivity ? "Disable Game Activity" : "Enable Game Activity",
        active: !showGameActivity,
        color: showGameActivity ? "default" : "danger",
    };
}

function refreshButton() {
    if (started && removeSlot) currentSlot().update(BUTTON_ID, buttonState());
}

function setGameActivity(enabled: boolean) {
    if (showGameActivity === enabled) return;
    showGameActivity = enabled;
    storage.set(STORAGE_KEY, enabled);
    applyPresence();
    refreshButton();
}

function registerButton() {
    removeSlot?.();
    removeSlot = undefined;
    if (!started) return;
    removeSlot = currentSlot().add(BUTTON_ID, {
        ...buttonState(),
        onClick: () => setGameActivity(!showGameActivity),
    });
}

interface Connection {
    id: string;
    type: string;
    name?: string;
    revoked?: boolean;
    show_activity?: boolean;
}

async function toggleSpotify(channelId: string, accountId?: string) {
    const { body } = await RestAPI.get<Connection[]>("/users/@me/connections");
    const connections = Array.isArray(body) ? body : [];
    const accounts = connections.filter(connection => connection.type === "spotify" && !connection.revoked && (!accountId || connection.id === accountId));
    if (!accounts.length) throw new Error("No matching Spotify account is connected.");
    if (accounts.length > 1) throw new Error(`Choose a Spotify account ID: ${accounts.map(account => account.name ? `${account.id} (${account.name})` : account.id).join(", ")}.`);
    const account = accounts[0];
    const show = !account.show_activity;
    await RestAPI.patch({ url: `/users/@me/connections/spotify/${account.id}`, body: { show_activity: show } });
    equicord.messages.sendBotMessage(channelId, show ? "Sharing Spotify activity." : "Spotify activity hidden.");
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
        started = true;
        showGameActivity = storage.get<boolean>(STORAGE_KEY, true);
        registerButton();
        if (!showGameActivity) applyPresence();
    },

    stop() {
        started = false;
        removeSlot?.();
        removeSlot = undefined;
        if (!showGameActivity) {
            showGameActivity = true;
            applyPresence();
        }
        lastPresence = undefined;
        injectedPresence = undefined;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(data: Record<string, any>) {
            if (!Array.isArray(data?.activities)) return;
            if (JSON.stringify(data) === injectedPresence) {
                injectedPresence = undefined;
            } else {
                lastPresence = data;
            }
            if (!showGameActivity) return { ...data, activities: filterGames(data.activities) };
        },
    },

    commands: [{
        name: "gameactivity",
        description: "Toggle sharing your current game or connected Spotify activity",
        usage: "/gameactivity [on|off|spotify [account-id]]",
        execute(ctx) {
            const arg = ctx.args[0]?.toLowerCase();
            if (arg === "spotify") {
                void toggleSpotify(ctx.channelId, ctx.args[1]).catch(error => {
                    equicord.messages.sendBotMessage(ctx.channelId, String(error));
                });
                return { cancel: true };
            }
            setGameActivity(arg === "on" || arg === "enable" ? true : arg === "off" || arg === "disable" ? false : !showGameActivity);
            return { reply: showGameActivity ? "Game Activity: Enabled" : "Game Activity: Disabled" };
        },
    }],
});
