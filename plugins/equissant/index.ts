const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const CROISSANT_URL = "https://github.com/Equicord/Equibored/raw/main/sounds/equissant/croissant.mp3";

const settings = definePluginSettings({
    amount: {
        type: OptionType.NUMBER,
        description: "amount of clicks to trigger crossant",
        default: 10,
    },
});

let counter = 0;

definePlugin({
    name: "Equissant",
    description: "Crossant every specified amount of clicks :trolley:",
    tags: ["Fun"],
    authors: [
        { name: "SomeAspy", id: "516750892372852754" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    stop() {
        counter = 0;
    },

    onBeforeMessageSend() {
        const trigger = Math.max(1, Number(settings.store.amount) || 10);
        counter += 1;
        if (counter >= trigger) {
            counter = 0;
            native.playAudio?.(CROISSANT_URL, 1);
        }
    },

    commands: [
        {
            name: "croissant",
            description: "Play the croissant sound right now",
            execute() {
                native.playAudio?.(CROISSANT_URL, 1);
                return { cancel: true };
            },
        },
    ],
});
