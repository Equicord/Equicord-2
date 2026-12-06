const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    showAtSymbol: {
        type: OptionType.BOOLEAN,
        description: "Whether the the @ symbol should be displayed on user mentions",
        default: true,
    },
});

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "MentionAvatars",
    description: "Shows user avatars and role icons inside mentions",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "SerStars", id: "861631850681729045" },
    ],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("mention-avatars", {
            label: "Mention Avatars",
            showAtSymbol: settings.store.showAtSymbol,
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
