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

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "BetterBackreading",
    description: "Improve backreading with earlier message loading and less rubberbanding.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Etorix", id: "94597845868355584" }],
    settings,

    start() {
        removeBtn = ui.chatButtons.add("better-backreading", {
            label: "Channel Opening Position",
            onClick(event) {
                const current = settings.store.channelOpenScrollMode;
                const idx = SCROLL_MODES.findIndex(m => m.value === current);
                const next = SCROLL_MODES[(idx + 1) % SCROLL_MODES.length];
                settings.store.channelOpenScrollMode = next.value;

                if (event.channelId) {
                    const recent = stores.messages(event.channelId, 1);
                    const latestId = recent[0]?.id;
                    if (latestId) {
                        const saved = storage.get<Record<string, string>>(HISTORY_KEY, {});
                        storage.set(HISTORY_KEY, { ...saved, [event.channelId]: String(latestId) });
                    }
                }

                native.showToast?.(`Channel opening position: ${next.label}`, "info");
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
