const { OptionType, definePlugin, definePluginSettings, dataStore, messages } = equicord;

const WORDS_KEY = "ContentWarning_flaggedWords";
let flaggedWords: string[] = [];

const settings = definePluginSettings({
    flagged: {
        type: OptionType.COMPONENT,
        description: "Configure trigger words to spoiler/blur automatically",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Comma-separated trigger words to blur/spoiler:", color: "muted" },
                    {
                        type: "input",
                        id: "cw-words",
                        value: flaggedWords.join(", "),
                        placeholder: "spiders, spoilers, flashing",
                        action: "set-words",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-words" && typeof value === "string") {
                flaggedWords = value.split(",").map(s => s.trim()).filter(Boolean);
                void dataStore.set(WORDS_KEY, flaggedWords);
            }
        },
    },
    onClick: {
        type: OptionType.BOOLEAN,
        description: "Only show trigger content on click instead of hover",
        default: false,
    },
});

function hasTriggerWord(text: string): boolean {
    if (!text || flaggedWords.length === 0) return false;
    const lower = text.toLowerCase();
    return flaggedWords.some(w => w && lower.includes(w.toLowerCase()));
}

definePlugin({
    name: "ContentWarning",
    description: "Allows you to specify certain trigger words that will be blurred by default. Hovering/Clicking on the blurred content will reveal it.",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "camila314", id: "738592270617542716" }],
    settings,

    async start() {
        const saved = await dataStore.get<string[]>(WORDS_KEY);
        if (Array.isArray(saved)) flaggedWords = saved.filter(x => typeof x === "string" && x.trim().length > 0);
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.content !== "string" || !data.content) return;
            if (data.content.startsWith("||") && data.content.endsWith("||")) return;
            if (hasTriggerWord(data.content)) {
                return { ...data, content: `||${data.content}||` };
            }
        },
    },

    commands: [
        {
            name: "cw",
            description: "Add, remove, or list ContentWarning trigger words",
            usage: "/cw <add|remove|list> [word]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const word = ctx.args.slice(1).join(" ").trim();
                if (sub === "add" && word) {
                    if (!flaggedWords.includes(word)) {
                        flaggedWords.push(word);
                        void dataStore.set(WORDS_KEY, flaggedWords);
                    }
                    messages.sendBotMessage(ctx.channelId, `Added trigger word "${word}" (${flaggedWords.length} total).`);
                } else if (sub === "remove" && word) {
                    flaggedWords = flaggedWords.filter(w => w.toLowerCase() !== word.toLowerCase());
                    void dataStore.set(WORDS_KEY, flaggedWords);
                    messages.sendBotMessage(ctx.channelId, `Removed trigger word "${word}".`);
                } else {
                    messages.sendBotMessage(ctx.channelId, flaggedWords.length ? `Trigger words: ${flaggedWords.join(", ")}` : "No trigger words configured.");
                }
                return { cancel: true };
            },
        },
    ],
});
