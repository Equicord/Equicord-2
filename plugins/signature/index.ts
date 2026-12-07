const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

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
        description: "Show the signature toggle in the chat bar.",
        default: true,
        onChange: syncSlots,
    },
    contextMenu: {
        type: OptionType.BOOLEAN,
        description: "Show the signature toggle in the chat input context menu.",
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

let removeButton: (() => void) | undefined;
let removeMenu: (() => void) | undefined;

function buttonState() {
    const active = settings.store.isEnabled;
    return { icon: "icons/Pencil.svg", active, color: active ? "danger" : "default", tooltip: active ? "Disable Signature" : "Enable Signature" };
}

function refreshButton() {
    if (removeButton) ui.chatButtons.update("signature", buttonState());
    if (removeMenu) ui.contextMenus.update("textarea-context", "signature", { label: buttonState().tooltip });
}

function toggle(enabled = !settings.store.isEnabled) {
    settings.store.isEnabled = enabled;
    refreshButton();
}

function syncSlots() {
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
            id: "signature",
            icon: "icons/Pencil.svg",
            label: buttonState().tooltip,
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
        { name: "rini" },
        { name: "Im_Banana", id: "635250116688871425" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    tags: ["Appearance", "Chat"],
    settings,
    start: syncSlots,
    stop() {
        removeButton?.();
        removeMenu?.();
        removeButton = removeMenu = undefined;
    },
    commands: [{
        name: "signature",
        description: "Toggle your signature",
        usage: "/signature [true|false]",
        execute({ rawArgs }) {
            const value = rawArgs.toLowerCase();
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
