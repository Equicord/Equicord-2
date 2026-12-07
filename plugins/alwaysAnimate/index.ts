const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    icons: {
        type: OptionType.BOOLEAN,
        description: "Always animate server icons, avatars, decor and more",
        default: true,
    },
    statusEmojis: {
        type: OptionType.BOOLEAN,
        description: "Always animate status emojis",
        default: true,
    },
    serverBanners: {
        type: OptionType.BOOLEAN,
        description: "Always animate server banners",
        default: true,
    },
    nameplates: {
        type: OptionType.BOOLEAN,
        description: "Always animate nameplates",
        default: true,
    },
    roleGradients: {
        type: OptionType.BOOLEAN,
        description: "Always animate role gradients",
        default: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "AlwaysAnimate",
    description: "Animates anything that can be animated",
    tags: ["Appearance", "Fun"],
    authors: [{ name: "Fiery", id: "890228870559698955" }],
    settings,

    start() {
        removeSlot = ui.profileSections.add("always-animate", {
            icon: "icons/Redo.svg",
            label: "Always Animate",
            icons: settings.store.icons,
            serverBanners: settings.store.serverBanners,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const user = userId ? stores.user(userId) : undefined;
                const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
                const guild = guildId ? stores.guild(String(guildId)) : undefined;

                const animatedAssets: string[] = [];
                if (typeof user?.avatar === "string" && user.avatar.startsWith("a_")) {
                    animatedAssets.push(`Avatar: https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.gif?size=1024`);
                }
                if (typeof user?.banner === "string" && user.banner.startsWith("a_")) {
                    animatedAssets.push(`Banner: https://cdn.discordapp.com/banners/${userId}/${user.banner}.gif?size=1024`);
                }
                if (typeof guild?.icon === "string" && guild.icon.startsWith("a_")) {
                    animatedAssets.push(`Server Icon: https://cdn.discordapp.com/icons/${guild.id}/${guild.icon}.gif?size=1024`);
                }
                if (typeof guild?.banner === "string" && guild.banner.startsWith("a_")) {
                    animatedAssets.push(`Server Banner: https://cdn.discordapp.com/banners/${guild.id}/${guild.banner}.gif?size=1024`);
                }

                const anyEnabled =
                    settings.store.icons ||
                    settings.store.statusEmojis ||
                    settings.store.serverBanners ||
                    settings.store.nameplates ||
                    settings.store.roleGradients;

                const lines = [
                    `Icons/Avatars: ${settings.store.icons ? "On" : "Off"}`,
                    `Status Emojis: ${settings.store.statusEmojis ? "On" : "Off"}`,
                    `Server Banners: ${settings.store.serverBanners ? "On" : "Off"}`,
                    `Nameplates: ${settings.store.nameplates ? "On" : "Off"}`,
                    `Role Gradients: ${settings.store.roleGradients ? "On" : "Off"}`,
                    animatedAssets.length ? `\nAnimated assets detected:\n${animatedAssets.join("\n")}` : "\nNo animated assets cached for this profile.",
                ];

                ui.modals.confirm({
                    title: "Always Animate",
                    body: lines.join("\n"),
                    confirmText: anyEnabled ? "Disable All Animations" : "Enable All Animations",
                    onConfirm() {
                        const next = !anyEnabled;
                        settings.store.icons = next;
                        settings.store.statusEmojis = next;
                        settings.store.serverBanners = next;
                        settings.store.nameplates = next;
                        settings.store.roleGradients = next;
                        ui.profileSections.update("always-animate", { icons: next, serverBanners: next });
                        native.showToast?.(`AlwaysAnimate: ${next ? "enabled" : "disabled"} all animation options.`, "info");
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
