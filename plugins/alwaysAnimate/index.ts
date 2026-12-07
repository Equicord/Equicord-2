const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const SLOT_ID = "always-animate";

function anyAnimationEnabled(): boolean {
    return (
        settings.store.icons ||
        settings.store.statusEmojis ||
        settings.store.serverBanners ||
        settings.store.nameplates ||
        settings.store.roleGradients
    );
}

function syncSlot(): void {
    const active = anyAnimationEnabled();
    ui.profileSections.update(SLOT_ID, {
        tooltip: active ? "Always Animate (Active)" : "Always Animate (Off)",
        active,
        color: active ? "brand" : "muted",
        icons: settings.store.icons,
        statusEmojis: settings.store.statusEmojis,
        serverBanners: settings.store.serverBanners,
        nameplates: settings.store.nameplates,
        roleGradients: settings.store.roleGradients,
    });
}

const settings = definePluginSettings({
    icons: {
        type: OptionType.BOOLEAN,
        description: "Always animate server icons, avatars, decor and more",
        default: true,
        onChange: syncSlot,
    },
    statusEmojis: {
        type: OptionType.BOOLEAN,
        description: "Always animate status emojis",
        default: true,
        onChange: syncSlot,
    },
    serverBanners: {
        type: OptionType.BOOLEAN,
        description: "Always animate server banners",
        default: true,
        onChange: syncSlot,
    },
    nameplates: {
        type: OptionType.BOOLEAN,
        description: "Always animate nameplates",
        default: true,
        onChange: syncSlot,
    },
    roleGradients: {
        type: OptionType.BOOLEAN,
        description: "Always animate role gradients",
        default: true,
        onChange: syncSlot,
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
        const active = anyAnimationEnabled();
        removeSlot = ui.profileSections.add(SLOT_ID, {
            icon: "icons/Sparkles.svg",
            tooltip: active ? "Always Animate (Active)" : "Always Animate (Off)",
            label: "Always Animate",
            active,
            color: active ? "brand" : "muted",
            icons: settings.store.icons,
            statusEmojis: settings.store.statusEmojis,
            serverBanners: settings.store.serverBanners,
            nameplates: settings.store.nameplates,
            roleGradients: settings.store.roleGradients,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const user = userId ? stores.user(userId) : undefined;
                const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
                const guild = guildId ? stores.guild(String(guildId)) : undefined;
                const presence = userId ? stores.presence(userId) : undefined;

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
                const customStatus = Array.isArray(presence?.activities)
                    ? presence.activities.find((a: any) => Number(a?.type) === 4 && a?.emoji?.animated && a?.emoji?.id)
                    : undefined;
                if (customStatus?.emoji?.id) {
                    animatedAssets.push(`Status Emoji: https://cdn.discordapp.com/emojis/${customStatus.emoji.id}.gif`);
                }

                const anyEnabled = anyAnimationEnabled();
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
                        syncSlot();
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

    gatewayBefore: {
        READY(data: Record<string, any>) {
            const us = data?.user_settings;
            if (!us || typeof us !== "object") return;
            let mutated = false;
            if ((settings.store.icons || settings.store.statusEmojis) && us.animate_emoji === false) {
                us.animate_emoji = true;
                mutated = true;
            }
            if (settings.store.icons && typeof us.animate_stickers === "number" && us.animate_stickers !== 0) {
                us.animate_stickers = 0;
                mutated = true;
            }
            if (mutated) return data;
        },
        USER_SETTINGS_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let mutated = false;
            if ((settings.store.icons || settings.store.statusEmojis) && data.animate_emoji === false) {
                data.animate_emoji = true;
                mutated = true;
            }
            if (settings.store.icons && typeof data.animate_stickers === "number" && data.animate_stickers !== 0) {
                data.animate_stickers = 0;
                mutated = true;
            }
            if (mutated) return data;
        },
    },
});
