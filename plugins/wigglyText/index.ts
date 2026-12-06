const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const STYLE_ID = "wiggly-text-keyframes";

const settings = definePluginSettings({
    intensity: {
        type: OptionType.SLIDER,
        description: "Animation intensity in px",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 4,
        onChange() {
            updateStyles();
        },
    },
});

function updateStyles(): void {
    const px = Number(settings.store.intensity) || 4;
    styles.register(
        STYLE_ID,
        `@keyframes vc-wiggle { 0%,100% { transform: translateY(-${px}px); } 50% { transform: translateY(${px}px); } }`,
    );
}

definePlugin({
    name: "WigglyText",
    description: "Adds a new markdown formatting that makes text wiggly.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [{ name: "Nexpid", id: "853550207039832084" }],
    settings,

    start() {
        updateStyles();
    },

    stop() {
        styles.unregister(STYLE_ID);
    },

    commands: [
        {
            name: "wiggly",
            description: "Wrap text in ~~wiggly~~ markdown syntax",
            usage: "/wiggly <text>",
            execute(ctx) {
                const text = ctx.rawArgs.trim();
                if (!text) return { cancel: true };
                return { content: `~${text}~` };
            },
        },
    ],
});
