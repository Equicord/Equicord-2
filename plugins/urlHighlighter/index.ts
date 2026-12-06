const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

interface PatternEntry {
    pattern: string;
    label: string;
}

const STORAGE_KEY = "patterns";
const URL_RE = /https?:\/\/[^\s<>()]+/gi;

let draftPattern = "";
let draftLabel = "";

function loadPatterns(): PatternEntry[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    if (!Array.isArray(raw)) return [];
    return raw.filter(
        (x): x is PatternEntry => Boolean(x && typeof x.pattern === "string" && x.pattern.length > 0),
    );
}

function savePatterns(list: PatternEntry[]): void {
    storage.set(STORAGE_KEY, list as unknown as Equicord.Json);
}

function globToRegex(glob: string): RegExp {
    const escaped = glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".");
    return new RegExp(escaped, "i");
}

function highlightText(text: string, rules: { re: RegExp; label: string }[]): string {
    return text.replace(URL_RE, url => {
        for (const r of rules) {
            if (r.re.test(url)) {
                const formatted = settings.store.boldUrls ? `**${url}**` : url;
                return r.label ? `${formatted} \`[${r.label}]\`` : `**${url}**`;
            }
        }
        return url;
    });
}

const settings = definePluginSettings({
    patterns: {
        type: OptionType.COMPONENT,
        description: "URL patterns to highlight using glob patterns.",
        render: (): Equicord.UiNode => {
            const list = loadPatterns();
            return {
                type: "card",
                gap: 8,
                padding: 10,
                bordered: true,
                children: [
                    { type: "heading", title: "Highlighted URL Patterns", description: "Glob patterns like *github.com* or *docs.*." },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "uh-pat", value: draftPattern, placeholder: "Glob pattern (e.g. *github.com*)", action: "draftPattern" },
                            { type: "input", id: "uh-lbl", value: draftLabel, placeholder: "Optional badge label", action: "draftLabel" },
                            { type: "button", id: "uh-add", label: "Add", variant: "primary", size: "small", action: "add" },
                        ],
                    },
                    ...list.map((entry, idx): Equicord.UiNode => ({
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "text", text: `${entry.pattern}${entry.label ? ` [${entry.label}]` : ""}`, size: 13 },
                            { type: "button", id: `uh-del-${idx}`, label: "Remove", variant: "danger_secondary", size: "small", action: `delete:${idx}` },
                        ],
                    })),
                ],
            };
        },
        onAction: (action, value) => {
            if (action === "draftPattern") draftPattern = (value ?? "").trim();
            else if (action === "draftLabel") draftLabel = (value ?? "").trim();
            else if (action === "add" && draftPattern) {
                savePatterns([...loadPatterns(), { pattern: draftPattern, label: draftLabel }]);
                draftPattern = "";
                draftLabel = "";
            } else if (action.startsWith("delete:")) {
                const idx = Number(action.slice("delete:".length));
                if (Number.isInteger(idx) && idx >= 0) {
                    const list = loadPatterns();
                    list.splice(idx, 1);
                    savePatterns(list);
                }
            }
        },
    },
    boldUrls: {
        type: OptionType.BOOLEAN,
        description: "Make highlighted URLs bold.",
        default: false,
    },
    highlightEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Also highlight URLs in embed content.",
        default: false,
    },
});

definePlugin({
    name: "UrlHighlighter",
    description: "Highlights URLs in messages that match your patterns.",
    authors: [{ name: "prism", id: "390884143749136386" }],
    tags: ["Appearance", "Customisation"],
    settings,

    stop() {
        draftPattern = "";
        draftLabel = "";
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const entries = loadPatterns();
            if (entries.length === 0) return;
            const rules = entries.map(e => ({ re: globToRegex(e.pattern), label: e.label }));
            let changed = false;
            if (typeof msg?.content === "string" && msg.content.includes("http")) {
                const next = highlightText(msg.content, rules);
                if (next !== msg.content) {
                    msg.content = next;
                    changed = true;
                }
            }
            if (settings.store.highlightEmbeds && Array.isArray(msg?.embeds)) {
                for (const embed of msg.embeds) {
                    if (typeof embed?.description === "string" && embed.description.includes("http")) {
                        const next = highlightText(embed.description, rules);
                        if (next !== embed.description) {
                            embed.description = next;
                            changed = true;
                        }
                    }
                }
            }
            if (changed) return msg;
        },
    },
});
