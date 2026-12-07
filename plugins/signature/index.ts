const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

let running = false;
let removeButton: (() => void) | undefined;
let removeMenu: (() => void) | undefined;

const settings = definePluginSettings({
    name: {
        type: OptionType.STRING,
        description: "The signature that will be added to the end of your messages",
        default: "a chronic discord user",
    },
    textHeader: {
        type: OptionType.STRING,
        description: "What header to preface text with",
        default: ">",
    },
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show an icon for toggling the plugin in the chat bar",
        default: true,
        onChange: syncSlots,
    },
    contextMenu: {
        type: OptionType.BOOLEAN,
        description: "Add option to toggle the functionality in the chat input context menu",
        default: true,
        onChange: syncSlots,
    },
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Toggle functionality",
        default: true,
        onChange: refreshButton,
    },
});

function buttonState() {
    const active = settings.store.isEnabled;
    return {
        icon: "icons/Pencil.svg",
        active,
        color: active ? "brand" : "default",
        tooltip: active ? "Disable Signature" : "Enable Signature",
    };
}

function refreshButton() {
    if (!running) return;
    const state = buttonState();
    if (removeButton) ui.chatButtons.update("signature", state);
    if (removeMenu) ui.contextMenus.update("textarea-context", "vc-Signature", { label: state.tooltip, active: state.active });
}

function toggle(enabled = !settings.store.isEnabled) {
    settings.store.isEnabled = enabled;
    refreshButton();
}

function syncSlots() {
    if (!running) return;
    if (settings.store.showIcon && !removeButton) {
        removeButton = ui.chatButtons.add("signature", {
            ...buttonState(),
            onClick: () => toggle(),
        });
    } else if (!settings.store.showIcon && removeButton) {
        removeButton();
        removeButton = undefined;
    }
    if (settings.store.contextMenu && !removeMenu) {
        removeMenu = ui.contextMenus.add("textarea-context", {
            id: "vc-Signature",
            icon: "icons/Pencil.svg",
            label: buttonState().tooltip,
            active: settings.store.isEnabled,
            onClick: () => toggle(),
        });
    } else if (!settings.store.contextMenu && removeMenu) {
        removeMenu();
        removeMenu = undefined;
    }
}

definePlugin({
    name: "Signature",
    description: "Automated fingerprint/end text",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "rini", id: "0" },
        { name: "Im_Banana", id: "635250116688871425" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    tags: ["Appearance", "Chat"],
    settings,
    start() {
        running = true;
        syncSlots();
    },
    stop() {
        running = false;
        removeButton?.();
        removeMenu?.();
        removeButton = removeMenu = undefined;
    },
    commands: [{
        name: "signature",
        description: "Toggle your signature",
        usage: "/signature [true|false]",
        execute({ rawArgs }) {
            const value = rawArgs.trim().toLowerCase();
            if (value && value !== "true" && value !== "false") return { reply: "Usage: /signature [true|false]" };
            toggle(value ? value === "true" : undefined);
            return { reply: settings.store.isEnabled ? "Signature enabled!" : "Signature disabled!" };
        },
    }],
    onBeforeMessageSend(_, message) {
        const { isEnabled, textHeader, name } = settings.store;
        if (isEnabled) message.content += `\n${textHeader ? textHeader + " " : ""}${name}`;
    },
});
