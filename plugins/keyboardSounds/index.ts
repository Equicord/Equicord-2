const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const base = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/keyboardSounds";
const packs = {
    operagx: { keys: ["click1.wav", "click2.wav", "click3.wav"], enter: [] },
    osu: { keys: ["key-press-1.mp3", "key-press-2.mp3", "key-press-3.mp3", "key-press-4.mp3"], enter: ["key-confirm.mp3"] },
};

function playSound(enter: boolean) {
    const volume = Math.max(0, Math.min(100, settings.store.volume)) / 100;
    if (!volume) return;
    const name = settings.store.soundPack === "osu" ? "osu" : "operagx";
    const pack = packs[name];
    const files = enter && pack.enter.length ? pack.enter : pack.keys;
    const file = files[Math.floor(Math.random() * files.length)];
    native.playAudio?.(`${base}/${name}/${file}`, volume);
}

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
    preview: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return { type: "button", id: "preview-keyboard-sound", label: "Preview sound", action: "preview" };
        },
        onAction(action: string) {
            if (action === "preview") playSound(false);
        },
    },
});

definePlugin({
    name: "KeyboardSounds",
    description: "Plays OperaGX or osu! keyboard sounds when you send a message.",
    tags: ["Fun"],
    authors: [
        { name: "HypedDomi", id: "354191516979429376" },
        { name: "Etorix", id: "94597845868355584" },
    ],
    settings,
    onBeforeMessageSend() { playSound(true); },
});
