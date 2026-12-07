const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const settings = definePluginSettings({
    toolTip: {
        type: OptionType.BOOLEAN,
        description: "Show member count on the server tooltip",
        default: true,
        restartNeeded: true,
    },
    memberList: {
        type: OptionType.BOOLEAN,
        description: "Show member count in the member list",
        default: true,
        restartNeeded: true,
    },
    voiceActivity: {
        type: OptionType.BOOLEAN,
        description: "Show voice activity with member count in the member list",
        default: true,
        onChange: refreshLabel,
    },
});

const detailsButton = { type: "button", id: "details", label: "Details", size: "small", action: "details" } as const;
const ICON = "icons/Friends.svg";
const counts = new Map<string, { online?: number; total?: number }>();
let removeSlot: (() => void) | undefined;
let activeGuildId: string | undefined;

function getCounts(guildId: string) {
    const guild = stores.guild(guildId);
    const live = counts.get(guildId);
    const total: number | undefined = live?.total ?? guild?.member_count ?? undefined;
    const online = live?.online;
    const voice = settings.store.voiceActivity
        ? stores.channels(guildId)
            .filter(channel => channel.type === 2 || channel.type === 13)
            .reduce((sum, channel) => sum + stores.voiceChannelUsers(channel.id).length, 0)
        : 0;
    return { total, online, voice };
}

function formatCount(value?: number): string {
    return value === undefined ? "?" : String(value);
}

function describe(guildId: string): string {
    const { online, total, voice } = getCounts(guildId);
    const voiceText = settings.store.voiceActivity ? ` · ${formatCount(voice)} in voice` : "";
    return `${formatCount(online)} online · ${formatCount(total)} members${voiceText}`;
}

function refreshLabel(): void {
    if (!removeSlot || !activeGuildId) return;
    const { online, total, voice } = getCounts(activeGuildId);
    const children: Equicord.UiNode[] = [
        { type: "notice", icon: ICON, text: `${formatCount(online)} online` },
        { type: "text", text: `${formatCount(total)} total`, color: "muted" },
    ];
    if (settings.store.voiceActivity && voice) {
        children.push({ type: "notice", icon: "icons/Headphones.svg", text: formatCount(voice) });
    }
    ui.memberList.update("member-count", {
        label: "Member Count",
        tooltip: describe(activeGuildId),
        node: {
            type: "row",
            gap: 4,
            wrap: true,
            children: [...children, detailsButton],
        },
    });
}

definePlugin({
    name: "MemberCount",
    description: "Shows the number of online members, total members, and users in voice channels on the server - in the member list and tooltip.",
    tags: ["Servers", "Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Commandtechno", id: "296776625432035328" },
        { name: "Apexo", id: "228548952687902720" },
    ],
    settings,

    start() {
        if (!settings.store.memberList) return;
        removeSlot = ui.memberList.add("member-count", {
            icon: "icons/Friends.svg",
            label: "Member Count",
            onClick(event) {
                const guildId = (event.channelId && stores.channel(event.channelId)?.guild_id) || event.guildId || activeGuildId;
                if (!guildId) return;
                activeGuildId = guildId;
                refreshLabel();
                if (settings.store.toolTip) {
                    ui.modals.alert(stores.guild(guildId)?.name || "Member Count", describe(guildId));
                }
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = undefined;
        activeGuildId = undefined;
        counts.clear();
    },

    gateway: {
        READY() {
            counts.clear();
            activeGuildId = undefined;
            ui.memberList.update("member-count", { label: "Member Count", node: detailsButton });
        },
        GUILD_MEMBER_LIST_UPDATE(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const groups: { id: string; count: number }[] = Array.isArray(data.groups) ? data.groups : [];
            const current = counts.get(guildId);
            const online = typeof data.online_count === "number"
                ? data.online_count
                : groups.length && groups.every(group => group.id !== "unknown" && typeof group.count === "number")
                    ? groups.reduce((sum, group) => sum + (group.id === "offline" ? 0 : group.count), 0)
                    : current?.online;
            const total = typeof data.member_count === "number" ? data.member_count : current?.total;
            counts.set(guildId, { online, total });
            activeGuildId = guildId;
            refreshLabel();
        },
        GUILD_UPDATE(data) {
            if (data?.id === activeGuildId) refreshLabel();
        },
        VOICE_STATE_UPDATE(data) {
            if (data?.guild_id === activeGuildId && settings.store.voiceActivity) refreshLabel();
        },
        GUILD_DELETE(data) {
            counts.delete(data?.id);
            if (data?.id === activeGuildId) {
                activeGuildId = undefined;
                ui.memberList.update("member-count", { label: "Member Count", node: detailsButton });
            }
        },
    },

    commands: [
        {
            name: "membercount",
            description: "Show online, total, and in-voice member counts for a server",
            usage: "/membercount [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id;
                const guild = guildId ? stores.guild(guildId) : undefined;
                messages.sendBotMessage(
                    ctx.channelId,
                    guild ? `${guild.name || guildId} · ${describe(guildId)}` : "Usage: /membercount [guildId]",
                );
                return { cancel: true };
            },
        },
    ],
});
