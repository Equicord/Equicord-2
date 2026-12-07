const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "CustomUserColors_colors";
let colors: Record<string, string> = {};
const cleanups: (() => void)[] = [];

function editColor(id: string, name: string) {
    const current = colors[id];
    const raw = (native.readClipboard?.() ?? "").trim();
    const hex = /^#?[0-9a-fA-F]{6}$/.test(raw) ? `#${raw.replace(/^#/, "").toLowerCase()}` : "";
    if (!hex && !current) {
        ui.modals.alert(`Custom Color — ${name}`, "Copy a #RRGGBB color to the clipboard and select Set Color again.");
        return;
    }
    ui.modals.confirm({
        title: `Custom Color — ${name}`,
        body: hex ? `Set the color to ${hex}?` : `Clear the current color (${current})?`,
        confirmText: hex ? "Set Color" : "Clear Color",
        onConfirm() {
            if (hex) colors[id] = hex;
            else delete colors[id];
            void dataStore.set(STORE_KEY, colors);
        },
    });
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
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeDropper.svg",
                id: "vc-custom-user-color",
                label: "Set Color",
                onClick(event) {
                    const id = event.userId;
                    if (!id) return;
                    const user = stores.user(id);
                    editColor(id, user?.global_name || user?.username || id);
                },
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/EyeDropper.svg",
                id: "vc-custom-group-dm-color",
                label: "Set Group DM Color",
                onClick(event) {
                    const id = event.channelId;
                    if (!id) return;
                    const channel = stores.channel(id);
                    if (Number(channel?.type) === 3) editColor(id, channel?.name || "Group DM");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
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
