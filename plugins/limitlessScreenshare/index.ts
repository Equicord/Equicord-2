const { OptionType, definePlugin, definePluginSettings } = equicord;

const DEFAULT_RESOLUTIONS = [
    { label: "480p", value: 480 },
    { label: "720p", value: 720 },
    { label: "1080p", value: 1080 },
    { label: "1440p", value: 1440 },
    { label: "Source", value: 0 },
];

const DEFAULT_FPSS = [
    { label: "15fps", value: 15 },
    { label: "30fps", value: 30 },
    { label: "60fps", value: 60 },
];

const settings = definePluginSettings({
    maxFPS: {
        description: "Max FPS for the range slider",
        default: 120,
        type: OptionType.NUMBER,
    },
    fpsComponent: {
        type: OptionType.COMPONENT,
        description: "FPS presets",
        render(): Equicord.UiNode {
            const list = Array.isArray(settings.store.fpss) ? settings.store.fpss : DEFAULT_FPSS;
            return {
                type: "text",
                text: `FPS presets: ${list.map((p: { label: string }) => p.label).join(", ")}`,
                size: 12,
                color: "muted",
            };
        },
    },
    maxResolution: {
        description: "Max Resolution for the range slider",
        default: 1080,
        type: OptionType.NUMBER,
    },
    resolutionComponent: {
        type: OptionType.COMPONENT,
        description: "Resolution presets",
        render(): Equicord.UiNode {
            const list = Array.isArray(settings.store.resolutions) ? settings.store.resolutions : DEFAULT_RESOLUTIONS;
            return {
                type: "text",
                text: `Resolution presets: ${list.map((p: { label: string }) => p.label).join(", ")}`,
                size: 12,
                color: "muted",
            };
        },
    },
    roundResolution: {
        description: "Round resolution to the nearest 10p",
        default: false,
        type: OptionType.BOOLEAN,
    },
    resolutions: {
        type: OptionType.CUSTOM,
        description: "",
        hidden: true,
        default: DEFAULT_RESOLUTIONS,
    },
    fpss: {
        type: OptionType.CUSTOM,
        description: "",
        hidden: true,
        default: DEFAULT_FPSS,
    },
});

definePlugin({
    name: "LimitlessScreenshare",
    description: "Adds a slider for screenshare resolution and fps.",
    tags: ["Utility", "Voice"],
    authors: [{ name: "KawaiianPizza", id: "501000986735673347" }],
    settings,
});
