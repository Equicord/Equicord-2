const { OptionType, definePlugin, definePluginSettings, storage, native, ui, stores } = equicord;

const HISTORY_KEY = "savedPositions";

const SCROLL_MODES = [
    { label: "Saved Position > Latest Message", value: "savedLatest" },
    { label: "Saved Position > Oldest Unread > Latest Message", value: "saved" },
    { label: "Oldest Unread > Latest Message", value: "unread" },
    { label: "Latest Message", value: "bottom" },
    { label: "Discord Default", value: "default" },
] as const;

const settings = definePluginSettings({
    imageScrollMargin: {
        type: OptionType.STRING,
        description: "How far ahead to load images, in pixels (300-3000).",
        default: "1500",
        restartNeeded: true,
    },
    messageLoadBuffer: {
        type: OptionType.STRING,
        description: "How far ahead to fetch more messages, in pixels (500-3000).",
        default: "1500",
        restartNeeded: true,
    },
    useDiscordMessageCount: {
        type: OptionType.BOOLEAN,
        description: "Let Discord choose how many messages to fetch based on your window and chat settings.",
        default: true,
    },
    messageCount: {
        type: OptionType.STRING,
        description: "How many messages to fetch per history request when the dynamic count is disabled (30-100).",
        default: "50",
    },
    channelOpenScrollMode: {
        type: OptionType.SELECT,
        description:
            'Where in the chat history to open channels. If you leave within 5 messages of the latest, "Saved Position" is considered unset and the next fallback is used. If your last-read message is older than the maximum age below, the channel is considered abandoned and "Oldest Unread" is considered unset.',
        options: [
            { label: "Saved Position > Latest Message", value: "savedLatest" },
            { label: "Saved Position > Oldest Unread > Latest Message", value: "saved", default: true },
            { label: "Oldest Unread > Latest Message", value: "unread" },
            { label: "Latest Message", value: "bottom" },
            { label: "Discord Default", value: "default" },
        ],
    },
    maximumLastReadAge: {
        type: OptionType.STRING,
        description: 'Maximum age of your last-read message, in minutes, to use the "Oldest Unread" fallback. Set to 0 for unlimited.',
        default: "10080",
    },
    showJumpToPresentSooner: {
        type: OptionType.BOOLEAN,
        description: "Shows the Jump To Present button when scrolled 5 or more messages above the latest.",
        default: true,
    },
    addChatbarButton: {
        type: OptionType.BOOLEAN,
        description: "Adds a chatbar button to quickly switch channel opening position.",
        default: false,
        onChange: syncButton,
    },
    clearSavedHistory: {
        type: OptionType.COMPONENT,
        description: "Clear saved backreading scroll positions",
        render(): Equicord.UiNode {
            const count = Object.keys(storage.get<Record<string, unknown>>(HISTORY_KEY, {})).length;
            return {
                type: "row",
                children: [
                    { type: "text", text: `Saved channel positions: ${count}`, size: 12, color: "muted" },
                    { type: "button", id: "bb-clear", label: "Clear Saved History", variant: "danger", action: "clear" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                storage.set(HISTORY_KEY, {});
                native.showToast?.("Cleared saved backreading history.");
            }
        },
    },
});

let removeBtn: (() => void) | undefined;
let removeMenu: (() => void) | undefined;

function openingPosition() {
    return SCROLL_MODES.find(mode => mode.value === settings.store.channelOpenScrollMode)?.label ?? "Channel Opening Position";
}

function syncButton() {
    if (!settings.store.addChatbarButton) {
        removeBtn?.();
        removeBtn = undefined;
        return;
    }
    if (removeBtn) return;
    removeBtn = ui.chatButtons.add("better-backreading", {
        icon: "icons/Clock.svg",
        tooltip: openingPosition(),
        onClick() {
            const current = settings.store.channelOpenScrollMode;
            const idx = SCROLL_MODES.findIndex(mode => mode.value === current);
            settings.store.channelOpenScrollMode = SCROLL_MODES[(idx + 1) % SCROLL_MODES.length].value;
            ui.chatButtons.update("better-backreading", { tooltip: openingPosition() });
        },
    });
}

definePlugin({
    name: "BetterBackreading",
    description: "Improve backreading with earlier message loading and less rubberbanding.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Etorix", id: "94597845868355584" }],
    settings,

    start() {
        syncButton();
        removeMenu = ui.contextMenus.add("message", {
            id: "better-backreading-save",
            icon: "icons/Pin.svg",
            label: "Save Reading Position",
            onClick({ channelId, messageId }) {
                if (!channelId || !messageId) return;
                const saved = storage.get<Record<string, string>>(HISTORY_KEY, {});
                storage.set(HISTORY_KEY, { ...saved, [channelId]: messageId });
            },
        });
    },

    stop() {
        removeBtn?.();
        removeMenu?.();
        removeBtn = removeMenu = undefined;
    },

    commands: [{
        name: "backread",
        description: "Jump to the saved reading position in the current channel",
        execute({ channelId }) {
            const messageId = storage.get<Record<string, string>>(HISTORY_KEY, {})[channelId];
            if (!messageId) return { reply: "Right-click a message to save a reading position." };
            if (!native.openExternal) return { reply: "Opening Discord links is unavailable on this build." };
            const guildId = stores.channel(channelId)?.guild_id ?? "@me";
            native.openExternal(`discord://-/channels/${guildId}/${channelId}/${messageId}`);
            return { cancel: true };
        },
    }],
});
