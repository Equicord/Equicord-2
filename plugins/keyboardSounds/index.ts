const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const PACK_SOUNDS: Record<string, string> = {
    operagx: "https://github.com/Equicord/Equibored/raw/main/sounds/keyboardSounds/operagx/click1.wav",
    osu: "https://github.com/Equicord/Equibored/raw/main/sounds/keyboardSounds/osu/key-press-1.wav",
};

const settings = definePluginSettings({
    volume: {
        description: "Volume of the keyboard sounds.",
        type: OptionType.SLIDER,
        markers: [0, 25, 50, 75, 100],
        default: 100,
    },
    soundPack: {
        description: "Sound pack to use.",
        type: OptionType.SELECT,
        options: [
            { label: "OperaGX", value: "operagx", default: true },
            { label: "osu!", value: "osu" },
        ],
    },
});

definePlugin({
    name: "KeyboardSounds",
    description: "Adds OperaGX or osu! sound effects when typing on your keyboard.",
    tags: ["Fun"],
    authors: [
        { name: "HypedDomi", id: "354191516979429376" },
        { name: "Etorix", id: "94597845868355584" },
    ],
    settings,

    onBeforeMessageSend() {
        const pack = settings.store.soundPack || "operagx";
        const vol = Math.max(0, Math.min(1, (Number(settings.store.volume) || 100) / 100));
        if (vol > 0) {
            native.playAudio?.(PACK_SOUNDS[pack] ?? PACK_SOUNDS.operagx, vol);
        }
    },
});
