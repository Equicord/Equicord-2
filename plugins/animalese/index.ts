const { OptionType, definePlugin, definePluginSettings, native, stores } = equicord;

const BASE_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/animalese";

const settings = definePluginSettings({
    volume: {
        type: OptionType.SLIDER,
        description: "Volume of the animalese sound",
        default: 0.5,
        markers: [0, 0.1, 0.25, 0.5, 0.6, 0.75, 1],
    },
    speed: {
        type: OptionType.SLIDER,
        description: "Speed of the animalese sound",
        default: 1,
        markers: [0.5, 0.75, 1, 1.25, 1.5],
    },
    pitch: {
        type: OptionType.SLIDER,
        description: "Pitch multiplier",
        default: 1,
        markers: [0.75, 0.8, 0.85, 1, 1.15, 1.25, 1.35, 1.5],
    },
    messageLengthLimit: {
        type: OptionType.NUMBER,
        description: "Maximum length of message to process",
        default: 50,
    },
    processOwnMessages: {
        type: OptionType.BOOLEAN,
        description: "Enable to yap your own messages too",
        default: true,
    },
    soundQuality: {
        type: OptionType.SELECT,
        description: "Quality of sound to use",
        options: [
            { label: "High", value: "high", default: true },
            { label: "Medium", value: "med" },
            { label: "Low", value: "low" },
            { label: "Lowest", value: "low" },
        ],
    },
});

definePlugin({
    name: "Animalese",
    description: "Plays animal crossing animalese for every message sent (they yap a lot)",
    tags: ["Customisation", "Fun"],
    authors: [
        { name: "ryanamay", id: "1262793452236570667" },
        { name: "Mocha", id: "808802000224518264" },
    ],
    settings,

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const content = typeof data?.content === "string" ? data.content.trim() : "";
            if (!content || data?.author?.bot) return;
            if (/https?:\/\/[^\s]+/.test(content)) return;
            const maxLen = Number(settings.store.messageLengthLimit) || 50;
            if (content.length > maxLen) return;
            const me = stores.me()?.id;
            if (!settings.store.processOwnMessages && me && String(data?.author?.id ?? "") === me) return;
            const firstLetter = content.toLowerCase().match(/[a-z]/)?.[0];
            if (!firstLetter) return;
            const idx = String(firstLetter.charCodeAt(0) - 96).padStart(2, "0");
            const quality = settings.store.soundQuality || "high";
            native.playAudio?.(`${BASE_URL}/${quality}/sound${idx}.wav`, Number(settings.store.volume) || 0.5);
        },
    },
});
