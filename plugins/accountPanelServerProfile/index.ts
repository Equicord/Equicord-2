const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native } = equicord;

const settings = definePluginSettings({
    prioritizeServerProfile: {
        type: OptionType.BOOLEAN,
        description: "Prioritize Server Profile when left clicking your account panel",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

async function openServerProfile(event: Equicord.UiClickEvent): Promise<void> {
    const me = stores.me();
    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
    const guild = guildId ? stores.guild(String(guildId)) : undefined;

    if (!me?.id) {
        native.showToast?.("Account information is not loaded yet.", "warning");
        return;
    }

    if (!guild) {
        const displayName = me.global_name || me.username || me.id;
        ui.modals.alert(
            "Account Profile",
            `User: ${displayName} (${me.id})\nNo active server context detected.\nPrioritize Server Profile: ${settings.store.prioritizeServerProfile ? "On" : "Off"}`,
        );
        return;
    }

    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    let member: Record<string, any> | undefined = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === String(me.id));

    try {
        const res = await RestAPI.get<Record<string, any>>({
            url: `/users/@me/guilds/${guild.id}/member`,
        });
        if (res.ok && res.body) {
            member = { ...(member ?? {}), ...res.body };
        }
    } catch {
        // Fall back to cached guild member data
    }

    const rolesMap = new Map<string, string>();
    for (const r of Array.isArray(guild.roles) ? guild.roles : []) {
        if (r?.id) rolesMap.set(String(r.id), String(r.name ?? r.id));
    }
    const roleIds: string[] = Array.isArray(member?.roles) ? member.roles.map(String) : [];
    const roleNames = roleIds.map(id => rolesMap.get(id) ?? id);

    const lines = [
        `Server: ${guild.name || guild.id}`,
        `Display Name: ${member?.nick || me.global_name || me.username || me.id}`,
        member?.nick ? `Nickname: ${member.nick}` : "Nickname: (none)",
        member?.joined_at ? `Joined: ${String(member.joined_at).slice(0, 10)}` : null,
        member?.bio ? `Server Bio: ${member.bio}` : null,
        `Roles (${roleNames.length}): ${roleNames.length ? roleNames.join(", ") : "None"}`,
    ].filter((line): line is string => Boolean(line));

    ui.modals.alert(`Server Profile — ${guild.name || guild.id}`, lines.join("\n"));
}

definePlugin({
    name: "AccountPanelServerProfile",
    description: "Right click your account panel in the bottom left to view your profile in the current server",
    tags: ["Appearance", "Servers"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Relitrix", id: "423165393901715456" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.userArea.add("account-panel-server-profile", {
                icon: "icons/UserSquare.svg",
                label: "Server Profile",
                prioritizeServerProfile: settings.store.prioritizeServerProfile,
                onClick(event) {
                    void openServerProfile(event);
                },
            }),
            ui.contextMenus.add("account", {
                icon: "icons/UserSquare.svg",
                id: "vc-view-server-profile",
                label: "View Server Profile",
                onClick(event) {
                    void openServerProfile(event);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
