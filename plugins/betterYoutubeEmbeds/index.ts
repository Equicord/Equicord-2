const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    fixBlockedEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Restore videos blocked from displaying in Discord, for example by UMG",
        default: true,
        restartNeeded: true,
    },
    blockAds: {
        type: OptionType.BOOLEAN,
        description: "Blocks ads in YouTube embeds and WatchTogether. Video may take some seconds to load, due to YouTube's anti-ad measures",
        default: true,
    },
    youtubeDescription: {
        type: OptionType.BOOLEAN,
        description: "Adds descriptions to youtube video embeds",
        default: false,
        restartNeeded: true,
    },
});

definePlugin({
    name: "BetterYouTubeEmbeds",
    description: "Block ads & bypass UMG blocks",
    tags: ["Media", "Utility"],
    authors: [
        { name: "coolelectronics", id: "696392247205298207" },
        { name: "lillith <3", id: "799319081723232267" },
        { name: "V", id: "343383572805058560" },
        { name: "arHSM", id: "841509053422632990" },
    ],
    settings,
});
