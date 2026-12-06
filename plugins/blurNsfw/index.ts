const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const STYLE_ID = "blur-nsfw";

const settings = definePluginSettings({
    blurAmount: {
        type: OptionType.NUMBER,
        description: "Blur Amount (in pixels)",
        default: 10,
        onChange() {
            applyStyle();
        },
    },
    blurAllChannels: {
        type: OptionType.BOOLEAN,
        description: "Blur attachments in all channels (not just NSFW)",
        default: false,
    },
    ignoredChannels: {
        type: OptionType.STRING,
        description: "List of channel IDs to not blur attachments in, separated by a space or comma",
        default: "",
    },
});

function applyStyle(): void {
    const px = Math.max(0, Number(settings.store.blurAmount) || 10);
    styles.register(
        STYLE_ID,
        `.vc-nsfw-img img, .vc-nsfw-img video { filter: blur(${px}px); transition: filter 0.2s; } .vc-nsfw-img:hover img, .vc-nsfw-img:hover video { filter: blur(0); }`,
    );
}

definePlugin({
    name: "BlurNSFW",
    description: "Blur attachments in NSFW channels until hovered",
    tags: ["Privacy", "Appearance"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        applyStyle();
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
