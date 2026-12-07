const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "CustomUserColors_colors";
const PRESET_COLORS = ["#5865f2", "#57f287", "#fee75c", "#eb459e", "#ed4245", "#1abc9c", "#e67e22", "#9b59b6"] as const;
let colors: Record<string, string> = {};
let removeMenu: (() => void) | null = null;

function defaultColorForUser(userId: string): string {
    let hash = 0;
    for (let i = 0; i < userId.length; i++) {
        hash = (hash * 31 + userId.charCodeAt(i)) >>> 0;
    }
    return PRESET_COLORS[hash % PRESET_COLORS.length];
}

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
            onClick(event) {
                const userId = event.userId || "";
                if (!userId) {
                    const entries = Object.entries(colors);
                    ui.modals.alert(
                        "Custom User Colors",
                        entries.length
                            ? entries.slice(0, 15).map(([id, hex]) => `• ${stores.user(id)?.username || id}: ${hex}`).join("\n")
                            : "No custom user colors saved yet. Use /usercolor <userId> <#rrggbb|clear>.",
                    );
                    return;
                }

                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || userId;
                const current = colors[userId];
                const clip = (native.readClipboard?.() ?? "").trim();
                const clipHex = /^#?[0-9a-fA-F]{6}$/.test(clip)
                    ? (clip.startsWith("#") ? clip : `#${clip}`).toLowerCase()
                    : "";

                if (clipHex) {
                    ui.modals.confirm({
                        title: `Change User Color — ${displayName}`,
                        body: `Set custom color for ${displayName} to ${clipHex}?\nCurrent color: ${current || "none"}`,
                        confirmText: `Apply ${clipHex}`,
                        onConfirm() {
                            colors[userId] = clipHex;
                            void dataStore.set(STORE_KEY, colors);
                            native.showToast?.(`Set custom color for ${displayName} to ${clipHex}.`, "success");
                        },
                    });
                    return;
                }

                if (current) {
                    ui.modals.confirm({
                        title: `Change User Color — ${displayName}`,
                        body: `Current custom color: ${current}\nCopy a #RRGGBB hex code to your clipboard to change it, or confirm to clear.`,
                        confirmText: "Clear Custom Color",
                        onConfirm() {
                            delete colors[userId];
                            void dataStore.set(STORE_KEY, colors);
                            native.showToast?.(`Cleared custom color for ${displayName}.`, "info");
                        },
                    });
                    return;
                }

                const suggested = defaultColorForUser(userId);
                ui.modals.confirm({
                    title: `Change User Color — ${displayName}`,
                    body: `No custom color is set for ${displayName}.\nCopy any #RRGGBB hex code to your clipboard to pick a specific color, or confirm to apply ${suggested}.`,
                    confirmText: `Apply ${suggested}`,
                    onConfirm() {
                        colors[userId] = suggested;
                        void dataStore.set(STORE_KEY, colors);
                        native.showToast?.(`Set custom color for ${displayName} to ${suggested}.`, "success");
                    },
                });
            },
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
