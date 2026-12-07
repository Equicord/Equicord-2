const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const base = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/keyboardSounds";
const TYPING_URL_RE = /^\/channels\/\d+\/typing(?:\?|$)/;

type SoundCategory = "others" | "backspaces" | "enters" | "caps" | "arrows";

const packs: Record<"operagx" | "osu", Partial<Record<SoundCategory, readonly string[]>> & { others: readonly string[]; }> = {
    operagx: {
        others: ["click1.wav", "click2.wav", "click3.wav"],
        backspaces: ["backspace.wav"],
    },
    osu: {
        others: ["key-press-1.mp3", "key-press-2.mp3", "key-press-3.mp3", "key-press-4.mp3"],
        backspaces: ["key-delete.mp3"],
        caps: ["key-caps.mp3"],
        enters: ["key-confirm.mp3"],
        arrows: ["key-movement.mp3"],
    },
};

function playSound(category: SoundCategory = "others") {
    const volume = Math.max(0, Math.min(100, Number(settings.store.volume) || 0)) / 100;
    if (!volume) return;
    const name = settings.store.soundPack === "osu" ? "osu" : "operagx";
    const pack = packs[name];
    const files = pack[category]?.length ? pack[category]! : pack.others;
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
        description: "Preview sounds from the selected pack.",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "preview-keyboard-sound", label: "Preview Key", icon: "icons/Play.svg", variant: "secondary", size: "small", action: "preview" },
                    { type: "button", id: "preview-keyboard-enter", label: "Preview Enter", icon: "icons/Play.svg", variant: "secondary", size: "small", action: "preview-enter" },
                    { type: "button", id: "preview-keyboard-backspace", label: "Preview Backspace", icon: "icons/Play.svg", variant: "secondary", size: "small", action: "preview-backspace" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "preview") playSound("others");
            else if (action === "preview-enter") playSound("enters");
            else if (action === "preview-backspace") playSound("backspaces");
        },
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
        playSound("enters");
    },
    onBeforeMessageEdit() {
        playSound("others");
    },
    onBeforeRestRequest(req) {
        if (req.method === "POST" && TYPING_URL_RE.test(req.url)) {
            playSound("others");
        }
    },
});
