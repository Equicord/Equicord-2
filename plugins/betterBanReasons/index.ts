const { OptionType, definePlugin, definePluginSettings, dataStore, messages, native } = equicord;

const REASONS_KEY = "BetterBanReasons_reasons";
let customReasons: string[] = [];

const settings = definePluginSettings({
    reasons: {
        description: "Your custom reasons",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Custom ban reasons (one per semicolon):", color: "muted" },
                    {
                        type: "input",
                        id: "ban-reasons",
                        value: customReasons.join("; "),
                        placeholder: "Spam; Raid; Scam links",
                        action: "set-reasons",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-reasons" && typeof value === "string") {
                customReasons = value.split(";").map(s => s.trim()).filter(Boolean);
                void dataStore.set(REASONS_KEY, customReasons);
            }
        },
    },
    isTextInputDefault: {
        type: OptionType.BOOLEAN,
        description: 'Shows a text input instead of a select menu by default. (Equivalent to clicking the "Other" option)',
        default: false,
    },
});

definePlugin({
    name: "BetterBanReasons",
    description: "Create custom reasons to use in the Discord ban modal, and/or show a text input by default instead of the options.",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Inbestigator", id: "761777382041714690" },
        { name: "yonn2222", id: "821835831844012103" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<string[]>(REASONS_KEY);
        if (Array.isArray(saved)) customReasons = saved.filter(x => typeof x === "string" && x.trim().length > 0);
    },

    commands: [
        {
            name: "banreason",
            description: "Manage or copy custom ban reason presets",
            usage: "/banreason [add|list|copy] [text|index]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const rest = ctx.args.slice(1).join(" ").trim();
                if (sub === "add" && rest) {
                    customReasons.push(rest);
                    void dataStore.set(REASONS_KEY, customReasons);
                    messages.sendBotMessage(ctx.channelId, `Added ban reason #${customReasons.length}: ${rest}`);
                } else if (sub === "copy") {
                    const idx = Math.max(0, Number(rest || 1) - 1);
                    const picked = customReasons[idx];
                    if (picked) {
                        native.copyToClipboard?.(picked);
                        messages.sendBotMessage(ctx.channelId, `Copied ban reason: ${picked}`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, "Ban reason index not found.");
                    }
                } else {
                    const lines = customReasons.map((r, i) => `${i + 1}. ${r}`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? lines.join("\n") : "No custom ban reasons saved.");
                }
                return { cancel: true };
            },
        },
    ],
});
