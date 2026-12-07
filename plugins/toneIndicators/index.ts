import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const DECO_ID = "tone-indicators";

const BUILTIN_INDICATORS: Record<string, string> = {
    j: "Joking",
    hj: "Half Joking",
    s: "Sarcastic",
    _sarc: "Sarcastic",
    gen: "Genuine",
    _g: "Genuine",
    genq: "Genuine Question",
    _gq: "Genuine Question",
    srs: "Serious",
    nsrs: "Non-Serious",
    pos: "Positive Connotation",
    _pc: "Positive Connotation",
    neu: "Neutral Connotation",
    neg: "Negative Connotation",
    _nc: "Negative Connotation",
    p: "Platonic",
    r: "Romantic",
    a: "Alterous",
    c: "Copypasta",
    l: "Lyrics",
    _ly: "Lyrics",
    lh: "Light-Hearted",
    nm: "Not Mad",
    lu: "A Little Upset",
    nbh: "Not Directed At Anybody Here",
    nay: "Not Directed At You",
    ay: "Directed At You",
    nsb: "Not Subtweeting",
    x: "Sexual Intent",
    _sx: "Sexual Intent",
    nx: "Non-Sexual Intent",
    _nsx: "Non-Sexual Intent",
    rh: "Rhetorical Question",
    _rt: "Rhetorical Question",
    t: "Teasing",
    ij: "Inside Joke",
    m: "Metaphorically",
    li: "Literally",
    hyp: "Hyperbole",
    ex: "Exaggeration",
    f: "Fake",
    q: "Quote",
    th: "Threat",
    cb: "Clickbait",
    ref: "Reference",
    nf: "Not Forced",
    nbr: "Not Being Rude",
    ot: "Off-Topic",
    nj: "Not Joking",
    naj: "Not A Joke",
};

const settings = definePluginSettings({
    prefix: {
        type: OptionType.STRING,
        description: "Prefix character(s) for tone indicators.",
        default: "/",
        onChange(value) {
            ui.messageDecorations.update(DECO_ID, { prefix: value || "/" });
        },
    },
    customIndicators: {
        type: OptionType.STRING,
        description: "Custom tone indicators (format: jk=Joking; srs=Serious)",
        default: "",
    },
});

function getCustomIndicators(): Record<string, string> {
    const raw = String(settings.store.customIndicators || "");
    const result: Record<string, string> = {};
    for (const entry of raw.split(";")) {
        const [key, ...rest] = entry.split("=");
        const trimmedKey = key?.trim().toLowerCase();
        const value = rest.join("=").trim();
        if (trimmedKey && value) {
            result[trimmedKey] = value;
        }
    }
    return result;
}

function stripLeadingPrefix(rawCode: string, prefix: string): string {
    const trimmed = rawCode.trim();
    if (prefix && trimmed.startsWith(prefix)) {
        return trimmed.slice(prefix.length);
    }
    return trimmed;
}

function lookupTone(rawCode: string): string | null {
    const prefix = settings.store.prefix || "/";
    const code = stripLeadingPrefix(rawCode, prefix).replace(/^_/, "").toLowerCase();
    if (!code) return null;
    const custom = getCustomIndicators();
    return (
        custom[code] ??
        custom[`_${code}`] ??
        BUILTIN_INDICATORS[code] ??
        BUILTIN_INDICATORS[`_${code}`] ??
        null
    );
}

function buildIndicatorRegex(): RegExp {
    const custom = getCustomIndicators();
    const allIndicators = new Set<string>();
    for (const key of Object.keys(BUILTIN_INDICATORS)) {
        allIndicators.add(key.replace(/^_/, ""));
    }
    for (const key of Object.keys(custom)) {
        allIndicators.add(key.replace(/^_/, ""));
    }
    const escaped = Array.from(allIndicators)
        .filter(Boolean)
        .map(ind => ind.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
        .sort((a, b) => b.length - a.length);

    const prefix = settings.store.prefix || "/";
    let escapedPrefix = prefix.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    if (/[*_~`|]/.test(prefix)) {
        escapedPrefix = `(?:\\\\${escapedPrefix}|${escapedPrefix})`;
    }
    return new RegExp(`(?:^|\\s)${escapedPrefix}(${escaped.join("|")})(?=\\s|$|[^\\s\\w/])`, "giu");
}

function extractTonesFromText(text: string): Array<{ code: string; meaning: string; }> {
    const re = buildIndicatorRegex();
    const seen = new Set<string>();
    const results: Array<{ code: string; meaning: string; }> = [];
    for (const match of text.matchAll(re)) {
        const code = match[1].toLowerCase();
        if (seen.has(code)) continue;
        const meaning = lookupTone(code);
        if (meaning) {
            seen.add(code);
            results.push({ code, meaning });
        }
    }
    return results;
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "ToneIndicators",
    description: "Show tooltips for tone indicators like /srs, /gen, etc. in sent messages.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add(DECO_ID, {
            icon: "icons/ChatSmile.svg",
            label: "Tone Indicators",
            tooltip: "Inspect tone indicators in this message",
            prefix: settings.store.prefix || "/",
            async onClick(event) {
                const prefix = settings.store.prefix || "/";
                const msg = await getContextMessage(event);
                const content = String(msg?.content ?? "");
                const found = content ? extractTonesFromText(content) : [];
                if (found.length) {
                    const lines = found.map(t => `• ${prefix}${t.code} — ${t.meaning}`);
                    ui.modals.alert("Tone Indicators in Message", lines.join("\n"));
                    return;
                }
                const commonKeys = ["j", "hj", "s", "srs", "gen", "genq", "lh", "pos", "neg", "t", "nm", "p", "r", "hyp", "rh", "ot", "nj"];
                const refLines = commonKeys.map(k => `• ${prefix}${k} — ${BUILTIN_INDICATORS[k]}`);
                const customRaw = String(settings.store.customIndicators || "").trim();
                if (customRaw) {
                    refLines.push("", `Custom: ${customRaw}`);
                }
                ui.modals.alert("Tone Indicators Reference", refLines.join("\n"));
                native.showToast?.("No tone indicators found in this message — opened reference.", "info");
            },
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
                const prefix = settings.store.prefix || "/";
                const code = stripLeadingPrefix(raw, prefix);
                const meaning = lookupTone(raw);
                messages.sendBotMessage(
                    ctx.channelId,
                    meaning ? `${prefix}${code} = ${meaning}` : `Unknown tone indicator "${raw}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
