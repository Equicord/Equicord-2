const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native } = equicord;

const settings = definePluginSettings({
    animate: {
        description: "Animate banners",
        type: OptionType.BOOLEAN,
        default: false,
    },
    preferNameplate: {
        description: "prefer nameplate over banner",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

let removeSlot: (() => void) | null = null;

async function inspectMemberBanner(event: Equicord.UiClickEvent): Promise<void> {
    const userId = event.userId || stores.me()?.id || "";
    if (!userId) {
        settings.store.animate = !settings.store.animate;
        native.showToast?.(`BannersEverywhere: animate banners ${settings.store.animate ? "enabled" : "disabled"}.`, "info");
        return;
    }

    const cachedUser = stores.user(userId);
    let bannerHash = typeof cachedUser?.banner === "string" ? cachedUser.banner : "";
    const displayName = cachedUser?.global_name || cachedUser?.username || userId;
    let bannerPath = `/banners/${userId}`;

    if (event.guildId || !bannerHash) {
        try {
            const res = await RestAPI.get<Record<string, any>>({
                url: `/users/${userId}/profile`,
                query: event.guildId ? { guild_id: event.guildId } : undefined,
            });
            const guildBanner = res.body?.guild_member_profile?.banner;
            if (event.guildId && typeof guildBanner === "string" && guildBanner) {
                bannerPath = `/guilds/${event.guildId}/users/${userId}/banners`;
                bannerHash = guildBanner;
            } else {
                const fetched = res.body?.user_profile?.banner || res.body?.user?.banner;
                if (typeof fetched === "string") bannerHash = fetched;
            }
        } catch {
            // Ignore fetch failure and fall back to settings toggle
        }
    }

    ui.memberList.update("banners-everywhere", { animate: settings.store.animate, preferNameplate: settings.store.preferNameplate });
    if (bannerHash) {
        const ext = bannerHash.startsWith("a_") && settings.store.animate ? "gif" : "png";
        const bannerUrl = `https://cdn.discordapp.com${bannerPath}/${bannerHash}.${ext}?size=1024`;
        native.copyToClipboard?.(bannerUrl);
        native.showToast?.(`Copied banner URL for ${displayName}.`, "success");
        ui.modals.confirm({
            title: `Banner — ${displayName}`,
            body: `Banner URL copied to clipboard:\n${bannerUrl}\n\nAnimate banners: ${settings.store.animate ? "On" : "Off"} | Prefer nameplate: ${settings.store.preferNameplate ? "On" : "Off"}`,
            confirmText: "Open in Browser",
            onConfirm() {
                native.openExternal?.(bannerUrl);
            },
        });
        return;
    }

    ui.modals.confirm({
        title: `Banners Everywhere — ${displayName}`,
        body: `No banner found for ${displayName}.\nAnimate banners: ${settings.store.animate ? "On" : "Off"}\nPrefer nameplate: ${settings.store.preferNameplate ? "On" : "Off"}`,
        confirmText: settings.store.animate ? "Disable Banner Animation" : "Enable Banner Animation",
        onConfirm() {
            settings.store.animate = !settings.store.animate;
            native.showToast?.(`BannersEverywhere: animate banners ${settings.store.animate ? "enabled" : "disabled"}.`, "info");
        },
    });
}

definePlugin({
    name: "BannersEverywhere",
    description: "Displays banners in the member list ",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "lillith <3", id: "799319081723232267" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        removeSlot = ui.memberList.add("banners-everywhere", {
            icon: "icons/Image.svg",
            label: "Member List Banners",
            animate: settings.store.animate,
            preferNameplate: settings.store.preferNameplate,
            onClick(event) {
                void inspectMemberBanner(event);
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
