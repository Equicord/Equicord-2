const { OptionType, definePlugin, definePluginSettings, ui, messages } = equicord;

const settings = definePluginSettings({
    showPluginMenu: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show the plugins menu in the toolbox",
    },
});

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "EquicordToolbox",
    description: "Adds a button next to the inbox button in the channel header that houses Equicord quick actions",
    tags: ["Voice", "Accessibility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        removeBtn = ui.headerBar.add("equicord-toolbox", {
            icon: "icons/Wrench.svg",
            label: "Toolbox",
            tooltip: "Equicord Toolbox",
            showPluginMenu: settings.store.showPluginMenu,
            onClick() {
                const counts = ui.counts();
                const summary = Object.entries(counts)
                    .map(([slot, n]) => `${slot}: ${n}`)
                    .join("\n");
                ui.modals.alert(
                    "Equicord Toolbox",
                    summary ? `Active UI extension slots:\n${summary}` : "No UI extensions currently registered.",
                );
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "toolbox",
            description: "Inspect active Equicord UI extension slots and quick actions",
            execute(ctx) {
                const counts = ui.counts();
                const summary = Object.entries(counts)
                    .map(([slot, n]) => `${slot}: ${n}`)
                    .join(" | ");
                messages.sendBotMessage(
                    ctx.channelId,
                    summary ? `Equicord Toolbox UI slots — ${summary}` : "Equicord Toolbox: no UI extensions registered.",
                );
                return { cancel: true };
            },
        },
    ],
});
