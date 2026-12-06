const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages } = equicord;

const STORE_KEY = "CustomUserColors_colors";
let colors: Record<string, string> = {};
let removeMenu: (() => void) | null = null;

const settings = definePluginSettings({
    dmList: {
        type: OptionType.BOOLEAN,
        description: "Users with custom colors defined will have their name in the dm list colored",
        default: true,
    },
    colorInServers: {
        type: OptionType.BOOLEAN,
        description: "If name colors should be changed within servers",
        default: true,
    },
});

definePlugin({
    name: "CustomUserColors",
    description: "Lets you add a custom color to any user, anywhere! Highly recommend to use with typingTweaks and roleColorEverywhere",
    tags: ["Appearance", "Customisation", "Chat"],
    authors: [{ name: "mochie", id: "1043599230247374869" }],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, string>>(STORE_KEY);
        if (saved && typeof saved === "object") colors = { ...saved };
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-custom-user-color",
            label: "Change User Color",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "usercolor",
            description: "Set, view, or clear a custom hex color for a user",
            usage: "/usercolor <userId> [#hex|clear]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                const arg = (ctx.args[1] || "").trim();
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /usercolor <userId> [#rrggbb|clear]");
                    return { cancel: true };
                }
                if (!arg) {
                    const cur = colors[userId];
                    messages.sendBotMessage(ctx.channelId, cur ? `Custom color for ${userId}: ${cur}` : `No custom color set for ${userId}.`);
                    return { cancel: true };
                }
                if (arg.toLowerCase() === "clear") {
                    delete colors[userId];
                    void dataStore.set(STORE_KEY, colors);
                    messages.sendBotMessage(ctx.channelId, `Cleared custom color for ${userId}.`);
                    return { cancel: true };
                }
                const hex = arg.startsWith("#") ? arg : `#${arg}`;
                if (!/^#[0-9a-fA-F]{6}$/.test(hex)) {
                    messages.sendBotMessage(ctx.channelId, `Invalid hex color "${arg}". Expected #RRGGBB.`);
                    return { cancel: true };
                }
                colors[userId] = hex.toLowerCase();
                void dataStore.set(STORE_KEY, colors);
                messages.sendBotMessage(ctx.channelId, `Set custom color for ${userId} to ${colors[userId]}.`);
                return { cancel: true };
            },
        },
    ],
});
