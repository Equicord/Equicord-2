const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    format: {
        type: OptionType.SELECT,
        description: "Choose the image format to use for non-animated images. Animated images will always use .webp",
        options: [
            { label: "webp", value: "webp", default: true },
            { label: "png", value: "png" },
            { label: "jpg", value: "jpg" },
        ],
    },
    imgSize: {
        type: OptionType.SELECT,
        description: "The image size to use",
        options: [
            { label: "128", value: "128" },
            { label: "256", value: "256" },
            { label: "512", value: "512" },
            { label: "1024", value: "1024", default: true },
            { label: "2048", value: "2048" },
            { label: "4096", value: "4096" },
        ],
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ViewIcons",
    description: "Makes avatars and banners in user profiles clickable, adds View Icon/Banner/Avatar Decoration entries in the user, server and group channel context menu.",
    tags: ["Media", "Servers", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "TheKodeToad", id: "706152404072267788" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "verticalsync.", id: "1280505961546649633" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", { id: "vc-view-avatar", label: "View Avatar" }),
            ui.contextMenus.add("user-context", { id: "vc-view-banner", label: "View Banner" }),
            ui.contextMenus.add("guild-context", { id: "vc-view-guild-icon", label: "View Icon" }),
            ui.contextMenus.add("gdm-context", { id: "vc-view-gdm-icon", label: "View Icon" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "avatar",
            description: "Copy the high-resolution CDN avatar URL for a user",
            usage: "/avatar [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const user = id ? stores.user(id) : undefined;
                if (!user) {
                    messages.sendBotMessage(ctx.channelId, `ViewIcons: user ${id || "?"} not cached.`);
                    return { cancel: true };
                }
                const size = settings.store.imgSize || "1024";
                const fmt = settings.store.format || "webp";
                const url = user.avatar
                    ? `https://cdn.discordapp.com/avatars/${id}/${user.avatar}.${String(user.avatar).startsWith("a_") ? "webp" : fmt}?size=${size}${String(user.avatar).startsWith("a_") ? "&animated=true" : ""}`
                    : `https://cdn.discordapp.com/embed/avatars/0.png`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied avatar URL: ${url}`);
                return { cancel: true };
            },
        },
        {
            name: "servericon",
            description: "Copy the high-resolution CDN icon URL for a server",
            usage: "/servericon [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!guild?.icon) {
                    messages.sendBotMessage(ctx.channelId, `ViewIcons: no icon found for server ${guildId || "?"}.`);
                    return { cancel: true };
                }
                const size = settings.store.imgSize || "1024";
                const fmt = String(guild.icon).startsWith("a_") ? "webp" : (settings.store.format || "webp");
                const url = `https://cdn.discordapp.com/icons/${guildId}/${guild.icon}.${fmt}?size=${size}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied server icon URL: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
