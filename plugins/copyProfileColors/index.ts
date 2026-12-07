const { definePlugin, ui, stores, messages, native } = equicord;

function toHex(color: number): string {
    return `#${(color & 0xffffff).toString(16).padStart(6, "0")}`;
}

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CopyProfileColors",
    description: "A plugin to copy people's profile gradient colors to clipboard.",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Crxa", id: "711604934201704469" },
        { name: "Cortex", id: "913205935319691335" },
        { name: "gir0fa", id: "1282734265955520545" },
    ],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-copy-profile-colors",
            label: "Copy Profile Colors",
            onClick(event) {
                const id = event.userId || stores.me()?.id || "";
                const user = id ? stores.user(id) : undefined;
                if (!user) { native.showToast?.("CopyProfileColors: user not cached", "warning"); return; }
                const themeColors: number[] | undefined = Array.isArray(user.theme_colors) ? user.theme_colors : undefined;
                if (themeColors && themeColors.length >= 2) {
                    const hex = `${toHex(themeColors[0])}, ${toHex(themeColors[1])}`;
                    native.copyToClipboard?.(hex);
                    native.showToast?.(`Copied profile gradient: ${hex}`, "success");
                } else if (typeof user.accent_color === "number") {
                    const hex = toHex(user.accent_color);
                    native.copyToClipboard?.(hex);
                    native.showToast?.(`Copied accent color: ${hex}`, "success");
                } else {
                    native.showToast?.("CopyProfileColors: no profile colors cached for user", "info");
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "profilecolors",
            description: "Copy a user's cached profile theme gradient or accent color as hex",
            usage: "/profilecolors [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const user = id ? stores.user(id) : undefined;
                if (!user) {
                    messages.sendBotMessage(ctx.channelId, `User ${id || "(unknown)"} not found in stores.`);
                    return { cancel: true };
                }
                const themeColors: number[] | undefined = Array.isArray(user.theme_colors) ? user.theme_colors : undefined;
                if (themeColors && themeColors.length >= 2) {
                    const hex = `${toHex(themeColors[0])}, ${toHex(themeColors[1])}`;
                    native.copyToClipboard?.(hex);
                    messages.sendBotMessage(ctx.channelId, `Copied profile gradient for ${id}: ${hex}`);
                } else if (typeof user.accent_color === "number") {
                    const hex = toHex(user.accent_color);
                    native.copyToClipboard?.(hex);
                    messages.sendBotMessage(ctx.channelId, `Copied profile accent color for ${id}: ${hex}`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `No profile colors cached for user ${id}.`);
                }
                return { cancel: true };
            },
        },
    ],
});
