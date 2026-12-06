const { OptionType, definePlugin, definePluginSettings } = equicord;

const GreetMode = {
    Greet: "Greet",
    NormalMessage: "Message",
} as const;

const settings = definePluginSettings({
    greetMode: {
        type: OptionType.SELECT,
        options: [
            { label: "Greet (you can only greet 3 times)", value: GreetMode.Greet, default: true },
            { label: "Normal Message (you can greet spam)", value: GreetMode.NormalMessage },
        ],
        description: "Choose the greet mode",
    },
});

definePlugin({
    name: "GreetStickerPicker",
    description: "Allows you to use any greet sticker instead of only the random one by right-clicking the 'Wave to say hi!' button",
    tags: ["Emotes", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,
});
