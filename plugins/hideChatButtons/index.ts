const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const BUTTON_ID = "hide-chat-buttons";

const settings = definePluginSettings({
    color: {
        type: OptionType.BOOLEAN,
        description: "Color it red when chat buttons are shown.",
        default: false,
        onChange: refreshButton,
    },
    open: {
        type: OptionType.BOOLEAN,
        description: "Show chat buttons by default.",
        default: false,
        onChange(value) {
            buttonsVisible = value;
            applyVisibility();
        },
    },
});

let removeBtn: (() => void) | undefined;
let buttonsVisible = false;
let syncTimer: number | undefined;
const hiddenByPlugin = new Map<string, { slot: string; id: string; owner: string }>();

function buttonState() {
    return {
        icon: buttonsVisible ? "icons/Eye.svg" : "icons/EyeSlash.svg",
        tooltip: buttonsVisible ? "Hide Chat Buttons" : "Show Chat Buttons",
        active: buttonsVisible,
        color: buttonsVisible && settings.store.color ? "danger" : "default",
    };
}

function refreshButton() {
    if (removeBtn) ui.chatButtons.update(BUTTON_ID, buttonState());
}

function restoreButtons() {
    for (const entry of hiddenByPlugin.values()) ui.setHidden(entry.slot, entry.id, false, entry.owner);
    hiddenByPlugin.clear();
}

function applyVisibility() {
    if (buttonsVisible) {
        restoreButtons();
    } else {
        for (const entry of ui.chatButtons.list() as (Equicord.UiExtensionEntry & { hidden?: boolean })[]) {
            if (entry.id === BUTTON_ID || entry.hidden) continue;
            if (ui.setHidden(entry.slot, entry.id, true, entry.owner)) hiddenByPlugin.set(`${entry.owner}:${entry.id}`, entry);
        }
    }
    refreshButton();
}

definePlugin({
    name: "HideChatButtons",
    description: "Able to hide the chat buttons",
    tags: ["Chat", "Utility"],
    authors: [{ name: "i am me", id: "984392761929256980" }],
    settings,

    start() {
        buttonsVisible = settings.store.open;
        removeBtn = ui.chatButtons.add(BUTTON_ID, {
            ...buttonState(),
            onClick() {
                buttonsVisible = !buttonsVisible;
                settings.store.open = buttonsVisible;
                applyVisibility();
            },
        });
        applyVisibility();
        syncTimer = setInterval(() => {
            if (!buttonsVisible) applyVisibility();
        }, 2000);
    },

    stop() {
        clearInterval(syncTimer);
        restoreButtons();
        removeBtn?.();
        removeBtn = undefined;
    },
});
