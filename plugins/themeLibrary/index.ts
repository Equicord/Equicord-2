const { OptionType, definePlugin, definePluginSettings, dataStore, native, messages } = equicord;

const TOKEN_KEY = "ThemeLibrary_uniqueToken";
const REMOVAL_URL =
    "https://github.com/Faf4a/plugins/issues/new?labels=removal&projects=&template=request_removal.yml&title=Theme+Removal";
const THEMES_API = "https://themes-delta.vercel.app/api/themes";

const settings = definePluginSettings({
    hideWarningCard: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide the warning card displayed at the top of the theme library tab",
        restartNeeded: false,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ThemeLibrary Buttons",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                children: [
                    { type: "text", text: "ThemeLibrary Auth & Removal", size: 12, color: "muted" },
                    {
                        type: "row",
                        children: [
                            { type: "button", id: "tl-copy", label: "Copy ThemeLibrary Token", action: "copy-token" },
                            { type: "button", id: "tl-deauth", label: "Deauthorize ThemeLibrary", action: "deauth" },
                            { type: "button", id: "tl-removal", label: "Request Theme Removal", action: "request-removal" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "copy-token") {
                const token = dataStore.get<string>(TOKEN_KEY);
                if (!token) {
                    native.showToast?.("No token to copy, try authorizing first!");
                    return;
                }
                native.copyToClipboard?.(String(token));
                native.showToast?.("Copied to Clipboard!");
            } else if (action === "deauth") {
                dataStore.del(TOKEN_KEY);
                native.showToast?.("Deauthorized ThemeLibrary.");
            } else if (action === "request-removal") {
                native.openExternal?.(REMOVAL_URL);
            }
        },
    },
});

definePlugin({
    name: "ThemeLibrary",
    description: "A library of themes for Vencord.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fafa", id: "428188716641812481" }],
    settings,

    commands: [
        {
            name: "themelib",
            description: "Search ThemeLibrary themes (usage: /themelib <query>)",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                void fetch(THEMES_API).then(async res => {
                    if (!res.ok) {
                        messages.sendBotMessage(ctx.channelId, `ThemeLibrary request failed (${res.status}).`);
                        return;
                    }
                    const items: Array<{ name?: string; description?: string; author?: { discord_name?: string } }> =
                        await res.json();
                    const matches = (Array.isArray(items) ? items : [])
                        .filter(t => !q || String(t.name ?? "").toLowerCase().includes(q) || String(t.description ?? "").toLowerCase().includes(q))
                        .slice(0, 8);
                    if (!matches.length) {
                        messages.sendBotMessage(ctx.channelId, `No themes matched "${q}".`);
                        return;
                    }
                    const lines = matches.map(t => `- **${t.name || "Untitled"}** by ${t.author?.discord_name || "unknown"}`);
                    messages.sendBotMessage(ctx.channelId, `ThemeLibrary results:\n${lines.join("\n")}`);
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "Could not reach ThemeLibrary API.");
                });
                return { cancel: true };
            },
        },
    ],
});
