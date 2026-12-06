const { OptionType, definePlugin, definePluginSettings, ui, messages } = equicord;

const BUILTIN_INDICATORS: Record<string, string> = {
    j: "Joking",
    hj: "Half-joking",
    s: "Sarcastic",
    srs: "Serious",
    nsrs: "Not serious",
    gen: "Genuine",
    g: "Genuine",
    genq: "Genuine question",
    lh: "Light-hearted",
    pos: "Positive connotation",
    neg: "Negative connotation",
    neu: "Neutral connotation",
    t: "Teasing",
    nm: "Not mad",
    lu: "A little upset",
    nbh: "Nobody here",
    sbtw: "Subtweeting",
    p: "Platonic",
    r: "Romantic",
    c: "Copypasta",
    l: "Lyrics",
    ly: "Lyrics",
    hyp: "Hyperbole",
    ex: "Exaggeration",
    rh: "Rhetorical question",
    rt: "Rhetorical question",
    th: "Threat",
    cb: "Clickbait",
    f: "Fake",
    q: "Quote",
    ref: "Reference",
    m: "Metaphorically",
    li: "Literally",
    ij: "Inside joke",
    nav: "Not a vent",
    v: "Vent",
    ot: "Off topic",
    aff: "Affectionate",
};

const settings = definePluginSettings({
    prefix: {
        type: OptionType.STRING,
        description: "Prefix character(s) for tone indicators.",
        default: "/",
    },
    customIndicators: {
        type: OptionType.STRING,
        description: "Custom tone indicators (format: jk=Joking; srs=Serious)",
        default: "",
    },
});

function lookupTone(rawCode: string): string | null {
    const prefix = settings.store.prefix || "/";
    const code = rawCode.trim().replace(prefix, "").toLowerCase();
    const customRaw = String(settings.store.customIndicators || "");
    for (const part of customRaw.split(";")) {
        const [k, v] = part.split("=").map(s => s?.trim());
        if (k && v && k.toLowerCase() === code) return v;
    }
    return BUILTIN_INDICATORS[code] ?? null;
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "ToneIndicators",
    description: "Show tooltips for tone indicators like /srs, /gen, etc. in sent messages.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("tone-indicators", {
            label: "Tone Indicators",
            prefix: settings.store.prefix,
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "tone",
            description: "Look up the meaning of a tone indicator (e.g. /tone srs or /tone /genq)",
            usage: "/tone <indicator>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /tone <indicator> (e.g. /tone srs, /tone genq, /tone lh)");
                    return { cancel: true };
                }
                const meaning = lookupTone(raw);
                messages.sendBotMessage(
                    ctx.channelId,
                    meaning ? `${settings.store.prefix}${raw.replace(settings.store.prefix, "")} = ${meaning}` : `Unknown tone indicator "${raw}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
