const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const LEVELS_KEY = "allowLevel";
const DEFAULT_LEVELS: Record<string, boolean> = {
    error: true,
    warn: false,
    trace: false,
    log: false,
    info: false,
    debug: false,
};

const settings = definePluginSettings({
    disableLoggers: {
        type: OptionType.BOOLEAN,
        description: "Disables Discords loggers",
        default: false,
        restartNeeded: true,
    },
    disableSpotifyLogger: {
        type: OptionType.BOOLEAN,
        description: "Disable the Spotify logger, which leaks account information and access token",
        default: true,
        restartNeeded: true,
    },
    whitelistedLoggers: {
        type: OptionType.STRING,
        description: "Semicolon (;) separated list of loggers to allow even if others are hidden",
        default: "GatewaySocket; Routing/Utils",
    },
    allowLevel: {
        type: OptionType.COMPONENT,
        description: "Allowed console log levels",
        render(): Equicord.UiNode {
            const levels = { ...DEFAULT_LEVELS, ...storage.get<Record<string, boolean>>(LEVELS_KEY, {}) };
            return {
                type: "stack",
                children: Object.keys(DEFAULT_LEVELS).map(lvl => ({
                    type: "switch" as const,
                    id: `cj-lvl-${lvl}`,
                    label: lvl.toUpperCase(),
                    value: Boolean(levels[lvl]),
                    action: `toggle:${lvl}`,
                })),
            };
        },
        onAction(action: string) {
            if (action.startsWith("toggle:")) {
                const lvl = action.slice(7);
                const levels = { ...DEFAULT_LEVELS, ...storage.get<Record<string, boolean>>(LEVELS_KEY, {}) };
                levels[lvl] = !levels[lvl];
                storage.set(LEVELS_KEY, levels);
            }
        },
    },
});

definePlugin({
    name: "ConsoleJanitor",
    description: "Disables annoying console messages/errors",
    tags: ["Developers", "Console", "Utility"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "sadan", id: "521819891141967883" },
    ],
    settings,
});
