import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, Settings } from "@api/Settings";
import { addUserAreaButton, openUserAreaButtonMenu, updateUserAreaButton } from "@api/UserArea";
import { UserStore } from "@api/Stores";
import { getUserSettingLazy, getUserSettingsProto, onUserSettingsChange } from "@api/UserSettings";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ShowCurrentGame = getUserSettingLazy<boolean>("status", "showCurrentGame")!;
const BUTTON_ID = "game-activity-toggle";

const settings = definePluginSettings({
    resumeTimes: {
        type: OptionType.CUSTOM,
        description: "",
        default: {} as Record<string, number>,
    },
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
        hidden: () => !Settings.plugins.EquicordToolbox?.enabled,
    },
});

let started = false;
let removeSlot: (() => void) | undefined;
let removeSettingsListener: (() => void) | undefined;
let spotifyAccounts: Connection[] | undefined;
let spotifyRequest = 0;

const durations = [
    ["For 15 Minutes", 15],
    ["For 1 Hour", 60],
    ["For 8 Hours", 480],
    ["For 24 Hours", 1440],
    ["For 3 Days", 4320],
    ["Forever", 0],
] as const;

let resumeInterval: number | undefined;
let changingGame = false;

function setResume(id: string, minutes: number) {
    const times = { ...settings.store.resumeTimes };
    if (minutes) times[id] = Date.now() + minutes * 60_000;
    else if (id in times) delete times[id];
    else return;
    settings.store.resumeTimes = times;
}

async function toggleActivity(minutes?: number, resume = false) {
    if (changingGame || !started) return;
    const owner = UserStore.getCurrentUser()?.id;
    if (minutes && !owner) return;
    changingGame = true;
    try {
        await ShowCurrentGame.updateSetting(minutes === undefined ? old => old === false : resume);
        if (owner && started) setResume(owner, minutes ?? 0);
    } catch {
        if (!resume) showToast?.("Could not change game activity.", "warning");
    } finally {
        changingGame = false;
        refreshButton();
    }
}

function resumeActivities() {
    const owner = UserStore.getCurrentUser()?.id;
    if (!started || !owner) return;
    const time = settings.store.resumeTimes[owner];
    if (time && !changingGame && getUserSettingsProto()) {
        if (ShowCurrentGame.getSetting() !== false) setResume(owner, 0);
        else if (time <= Date.now()) void toggleActivity(0, true);
    }
}

function gameChoices() {
    const owner = UserStore.getCurrentUser()?.id;
    if (!owner || ShowCurrentGame.getSetting() === false) return [];
    return durations.map(([label, minutes]) => ({
        id: `game-${minutes}`,
        label,
        action() {
            if (owner === UserStore.getCurrentUser()?.id && ShowCurrentGame.getSetting() !== false) void toggleActivity(minutes);
        },
    }));
}

function buttonState() {
    const showGameActivity = ShowCurrentGame.getSetting() !== false;
    return {
        icon: settings.store.oldIcon
            ? "icons/Joystick.svg"
            : showGameActivity ? "equicord/user-area/game-controller.svg" : "equicord/user-area/game-controller-slash.svg",
        tooltip: showGameActivity ? "Disable Game Activity" : "Enable Game Activity",
        slash: settings.store.oldIcon && !showGameActivity,
        contextMenu: true,
        redGlow: !showGameActivity,
    };
}

function refreshButton() {
    if (started && removeSlot) updateUserAreaButton(BUTTON_ID, buttonState());
}

function updateConnections(connections?: Connection[]) {
    spotifyRequest++;
    spotifyAccounts = connections?.filter(c => c.type === "spotify" && !c.revoked);
    refreshButton();
}

function spotifyMenu(): Equicord.UiMenuItem[] {
    const accounts = spotifyAccounts ?? [];
    return accounts.map(account => {
        const checked = Boolean(account.show_activity);
        return {
            id: `vc-toggle-spotify-${account.id}`,
            label: accounts.length === 1 ? "Share Spotify Activity" : `Share Spotify Activity (${account.name})`,
            checked,
            action() {
                if (!started || !removeSlot || spotifyAccounts !== accounts || Boolean(account.show_activity) !== checked) return;
                account.show_activity = !checked;
                RestAPI.patch({ url: `/users/@me/connections/${account.type}/${account.id}`, body: { show_activity: !checked } })
                    .catch(() => { account.show_activity = checked; });
            },
        };
    });
}

async function openActivityMenu(): Promise<void> {
    if (!spotifyAccounts) {
        const request = ++spotifyRequest;
        const response = await RestAPI.get<Connection[]>("/users/@me/connections").catch(() => null);
        if (!started || !removeSlot || request !== spotifyRequest) return;
        if (Array.isArray(response?.body)) updateConnections(response.body);
    }
    const owner = UserStore.getCurrentUser()?.id;
    const enabled = ShowCurrentGame.getSetting() !== false;
    const request = spotifyRequest;
    openUserAreaButtonMenu(BUTTON_ID, [{
        id: "vc-toggle-game-activity",
        label: enabled ? "Disable Game Activity" : "Enable Game Activity",
        children: gameChoices(),
        action() {
            if (request !== spotifyRequest || owner !== UserStore.getCurrentUser()?.id) return;
            if (enabled === (ShowCurrentGame.getSetting() !== false)) void toggleActivity();
        },
    }, ...spotifyMenu()]);
}

function registerButton() {
    spotifyRequest++;
    removeSlot?.();
    removeSlot = undefined;
    if (!started || settings.store.location === "TOOLBOX") return;
    removeSlot = addUserAreaButton(BUTTON_ID, {
        ...buttonState(),
        onClick: () => void toggleActivity(),
        onContextMenu: () => {
            void openActivityMenu();
        },
    });
}

interface Connection {
    id: string;
    type: string;
    name?: string;
    revoked?: boolean;
    show_activity?: boolean;
}

definePlugin({
    name: "GameActivityToggle",
    description: "Toggle game and Spotify activity or pause game activity for a set time.",
    tags: ["Activity", "Shortcuts"],
    authors: [Devs.Nuckyz, Devs.RuukuLada],
    isVencord: true,
    settings,

    toolboxActions() {
        if (settings.store.location !== "TOOLBOX") return null;
        const choices = gameChoices().map(choice => ({ ...choice, checked: false }));
        const actions: Equicord.ToolboxActions = {
            "Enable Game Activity": { checked: ShowCurrentGame.getSetting() !== false, action: () => void toggleActivity() },
        };
        if (choices.length) actions["Pause Game Activity"] = { choices };
        return actions;
    },

    start() {
        started = true;
        registerButton();
        removeSettingsListener = onUserSettingsChange(() => {
            refreshButton();
            resumeActivities();
        });
        resumeActivities();
        resumeInterval = setInterval(resumeActivities, 30_000);
    },

    gateway: {
        READY(data: { connected_accounts?: Connection[]; }) {
            updateConnections(Array.isArray(data.connected_accounts) ? data.connected_accounts : undefined);
            resumeActivities();
        },
        USER_CONNECTIONS_UPDATE() {
            updateConnections();
        },
    },

    stop() {
        started = false;
        clearInterval(resumeInterval);
        resumeInterval = undefined;
        removeSlot?.();
        removeSlot = undefined;
        removeSettingsListener?.();
        removeSettingsListener = undefined;
        updateConnections();
    },
});
