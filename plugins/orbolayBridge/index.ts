const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const settings = definePluginSettings({
    port: {
        type: OptionType.NUMBER,
        description: "Port to connect to",
        default: 6888,
        restartNeeded: true,
    },
    openConfig: {
        type: OptionType.COMPONENT,
        description: "Open Orbolay settings",
        render(): Equicord.UiNode {
            return { type: "button", id: "orbolay-cfg", label: "Open Orbolay settings", action: "open-config" };
        },
        onAction(action: string) {
            if (action === "open-config") {
                native.showToast?.(`Orbolay bridge configured for port ${settings.store.port}.`);
            }
        },
    },
});

definePlugin({
    name: "OrbolayBridge",
    description: "Bridge plugin to connect Orbolay to Discord",
    tags: ["Utility", "Voice"],
    authors: [{ name: "SpikeHD", id: "221757857836564485" }],
    settings,
});
