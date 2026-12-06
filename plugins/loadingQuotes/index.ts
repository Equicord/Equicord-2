const { OptionType, definePlugin, definePluginSettings, messages } = equicord;

const PRESET_QUOTES = [
    "Did you know? Equicord runs natively in Rust on Phoenix!",
    "Reticulating splines...",
    "There are no bugs, only undocumented features.",
    "Always trust your local cache.",
    "Keep calm and patch GPUI.",
];

const settings = definePluginSettings({
    replaceEvents: {
        description: "Should this plugin also apply during events with special event themed quotes? (e.g. Halloween)",
        type: OptionType.BOOLEAN,
        default: true,
    },
    enablePluginPresetQuotes: {
        description: "Enable the quotes preset by this plugin",
        type: OptionType.BOOLEAN,
        default: true,
    },
    enableDiscordPresetQuotes: {
        description: "Enable Discord's preset quotes (including event quotes, during events)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    additionalQuotes: {
        description: "Additional custom quotes to possibly appear, separated by the below delimiter",
        type: OptionType.STRING,
        default: "",
    },
    additionalQuotesDelimiter: {
        description: "Delimiter for additional quotes",
        type: OptionType.STRING,
        default: "|",
    },
});

function pickQuote(): string {
    const pool: string[] = [];
    if (settings.store.enablePluginPresetQuotes) pool.push(...PRESET_QUOTES);
    const custom = String(settings.store.additionalQuotes || "").trim();
    if (custom) {
        const delim = settings.store.additionalQuotesDelimiter || "|";
        pool.push(...custom.split(delim).map(s => s.trim()).filter(Boolean));
    }
    if (!pool.length) return "Equicord";
    return pool[Math.floor(Math.random() * pool.length)];
}

definePlugin({
    name: "LoadingQuotes",
    description: "Replace Discords loading quotes",
    tags: ["Appearance", "Fun", "Customisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "KraXen72", id: "379304073515499530" },
        { name: "UlyssesZhan", id: "586808226058862623" },
    ],
    settings,

    commands: [
        {
            name: "loadingquote",
            description: "Pick a random loading quote from your configured LoadingQuotes pool",
            execute(ctx) {
                messages.sendBotMessage(ctx.channelId, pickQuote());
                return { cancel: true };
            },
        },
    ],
});
