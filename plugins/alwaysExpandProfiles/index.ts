const { definePlugin, ui, stores, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

async function openFullProfileModal(event: Equicord.UiClickEvent): Promise<void> {
    const userId = event.userId || stores.me()?.id || "";
    if (!userId) {
        native.showToast?.("No user selected to expand profile for.", "warning");
        return;
    }

    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
    let profile: Record<string, any> | undefined;
    try {
        const res = await RestAPI.get<Record<string, any>>({
            url: `/users/${userId}/profile`,
            query: {
                with_mutual_guilds: true,
                with_mutual_friends_count: true,
                ...(guildId ? { guild_id: String(guildId) } : {}),
            },
        });
        if (res.ok && res.body) profile = res.body;
    } catch {
        // Fall back to locally cached user store data
    }

    const user = profile?.user ?? stores.user(userId);
    const displayName = user?.global_name || user?.username || userId;
    const bio = profile?.user_profile?.bio || user?.bio || "";
    const pronouns = profile?.user_profile?.pronouns || "";
    const guildProfile = profile?.guild_member_profile;
    const connected: any[] = Array.isArray(profile?.connected_accounts) ? profile.connected_accounts : [];
    const mutualGuilds: any[] = Array.isArray(profile?.mutual_guilds) ? profile.mutual_guilds : [];

    const lines = [
        `Display Name: ${displayName}`,
        user?.username ? `Username: @${user.username}` : null,
        `User ID: ${userId}`,
        pronouns ? `Pronouns: ${pronouns}` : null,
        bio ? `Bio:\n${bio}` : null,
        guildProfile?.bio ? `Server Bio:\n${guildProfile.bio}` : null,
        typeof profile?.mutual_friends_count === "number" ? `Mutual Friends: ${profile.mutual_friends_count}` : null,
        mutualGuilds.length ? `Mutual Servers: ${mutualGuilds.length}` : null,
        connected.length ? `Connections: ${connected.map(c => `${c.type}: ${c.name}`).join(", ")}` : null,
    ].filter((line): line is string => Boolean(line));

    ui.modals.alert(`Full Profile — ${displayName}`, lines.join("\n"));
}

definePlugin({
    name: "AlwaysExpandProfiles",
    description: "Always expands profile popouts to the full modal",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "thororen", id: "848339671629299742" }],

    start() {
        cleanups.push(
            ui.profileSections.add("always-expand-profiles", {
                icon: "icons/Maximize.svg",
                tooltip: "Open Full Profile Modal",
                label: "Expand Full Profile",
                color: "brand",
                onClick(event) {
                    void openFullProfileModal(event);
                },
            }),
            ui.contextMenus.add("user-context", {
                id: "vc-always-expand-profile",
                icon: "icons/Maximize.svg",
                label: "View Full Profile",
                onClick(event) {
                    void openFullProfileModal(event);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
