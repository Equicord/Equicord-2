const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

interface ProfileResponse {
    user_profile?: { theme_colors?: number[]; };
    guild_member_profile?: { theme_colors?: number[]; };
}

function toHex(color: number): string {
    return `#${(color & 0xffffff).toString(16).padStart(6, "0")}`;
}

async function fetchColors(userId: string, guildId?: string): Promise<string | undefined> {
    const { body } = await RestAPI.get<ProfileResponse>({
        url: `/users/${userId}/profile`,
        query: { guild_id: guildId },
    });
    const colors = guildId ? body?.guild_member_profile?.theme_colors : body?.user_profile?.theme_colors;
    if (!Array.isArray(colors) || typeof colors[0] !== "number" || typeof colors[1] !== "number") return;
    return `Primary-color ${toHex(colors[0])}, Secondary-Color ${toHex(colors[1])}`;
}

async function copyColors(userId?: string, guildId?: string): Promise<string> {
    if (!userId) return "No user selected.";
    try {
        const formatted = await fetchColors(userId, guildId);
        if (!formatted) return "No profile colors found.";
        return native.copyToClipboard?.(formatted)
            ? "Profile colors copied to clipboard."
            : "Could not copy profile colors.";
    } catch {
        return "Could not fetch profile colors.";
    }
}

const cleanups: (() => void)[] = [];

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
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeDropper.svg",
                id: "vc-copy-profile-colors",
                label: "Copy Profile Colors",
                async onClick(event) {
                    native.showToast?.(await copyColors(event.userId));
                },
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeDropper.svg",
                id: "vc-copy-server-profile-colors",
                label: "Copy Server Profile Colors",
                async onClick(event) {
                    const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
                    if (!guildId) {
                        native.showToast?.("No server selected.");
                        return;
                    }
                    native.showToast?.(await copyColors(event.userId, guildId));
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "profilecolors",
            description: "Copy a user's profile theme gradient",
            usage: "/profilecolors [userId] [guildId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id;
                const guildId = ctx.args[1]?.replace(/\D/g, "") || undefined;
                void copyColors(userId, guildId).then(result => messages.sendBotMessage(ctx.channelId, result));
                return { cancel: true };
            },
        },
    ],
});
