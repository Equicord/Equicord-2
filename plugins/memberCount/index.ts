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

const detailsButton: Equicord.UiNode = {
    type: "button",
    id: "details",
    label: "Details",
    tooltip: "Show server member count details",
    icon: "icons/CircleInformation.svg",
    size: "small",
    action: "details",
};
const ICON = "icons/Friends.svg";
const VOICE_ICON = "icons/VoiceNormal.svg";
const counts = new Map<string, { online?: number; total?: number }>();
const cleanups: (() => void)[] = [];
let hasMemberListSlot = false;
let activeGuildId: string | undefined;

let formatter: Intl.NumberFormat | null = null;
function formatCount(value?: number): string {
    if (value === undefined || !Number.isFinite(value)) return "?";
    try {
        formatter ??= new Intl.NumberFormat();
        return formatter.format(value);
    } catch {
        return String(value);
    }
}

function getCounts(guildId: string) {
    const guild = stores.guild(guildId);
    const live = counts.get(guildId);
    const total: number | undefined = live?.total ?? guild?.member_count ?? undefined;
    const online = live?.online ?? (typeof guild?.approximate_presence_count === "number" ? guild.approximate_presence_count : undefined);
    const voice = settings.store.voiceActivity
        ? stores.channels(guildId)
            .filter(channel => channel.type === 2 || channel.type === 13)
            .reduce((sum, channel) => sum + stores.voiceChannelUsers(channel.id).length, 0)
        : 0;
    return { total, online, voice };
}

function describe(guildId: string, includeVoice = settings.store.voiceActivity): string {
    const { online, total, voice } = getCounts(guildId);
    const voiceText = includeVoice && voice > 0 ? ` · ${formatCount(voice)} in voice` : "";
    return `${formatCount(online)} online · ${formatCount(total)} members${voiceText}`;
}

function refreshLabel(): void {
    if (!hasMemberListSlot || !activeGuildId) return;
    const { online, total, voice } = getCounts(activeGuildId);
    const children: Equicord.UiNode[] = [
        { type: "notice", icon: ICON, text: `${formatCount(online)} online` },
        { type: "text", text: `${formatCount(total)} total`, color: "muted" },
    ];
    if (settings.store.voiceActivity && voice > 0) {
        children.push({ type: "notice", icon: VOICE_ICON, text: formatCount(voice) });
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
        if (settings.store.memberList) {
            hasMemberListSlot = true;
            cleanups.push(
                ui.memberList.add("member-count", {
                    icon: ICON,
                    label: "Member Count",
                    tooltip: "Show online, total, and in-voice member counts",
                    onClick(event) {
                        const guildId = (event.channelId && stores.channel(event.channelId)?.guild_id) || event.guildId || activeGuildId;
                        if (!guildId) return;
                        activeGuildId = guildId;
                        refreshLabel();
                        ui.modals.alert(stores.guild(guildId)?.name || "Member Count", describe(guildId));
                    },
                }),
            );
        }
        if (settings.store.toolTip) {
            cleanups.push(
                ui.contextMenus.add("guild-context", {
                    id: "vc-member-count-guild",
                    icon: ICON,
                    label: "Member Count",
                    onClick(event) {
                        const guildId = event.guildId || activeGuildId;
                        if (!guildId) return;
                        ui.modals.alert(stores.guild(guildId)?.name || "Member Count", describe(guildId, false));
                    },
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        hasMemberListSlot = false;
        activeGuildId = undefined;
        counts.clear();
    },

    gateway: {
        READY() {
            counts.clear();
            activeGuildId = undefined;
            if (hasMemberListSlot) {
                ui.memberList.update("member-count", { label: "Member Count", node: detailsButton });
            }
        },
        GUILD_CREATE(data) {
            const guildId = data?.id;
            if (!guildId) return;
            const current = counts.get(guildId);
            const total = typeof data.member_count === "number" ? data.member_count : current?.total;
            const online = typeof data.approximate_presence_count === "number" ? data.approximate_presence_count : current?.online;
            if (total !== undefined || online !== undefined) {
                counts.set(guildId, { online, total });
            }
            if (guildId === activeGuildId) refreshLabel();
        },
        GUILD_MEMBER_LIST_UPDATE(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const groups: { id: string; count: number }[] = Array.isArray(data.groups) ? data.groups : [];
            const current = counts.get(guildId);
            const online = typeof data.online_count === "number"
                ? data.online_count
                : groups.length && groups[0].id !== "unknown" && groups.every(group => typeof group.count === "number")
                    ? groups.reduce((sum, group) => sum + (group.id === "offline" ? 0 : group.count), 0)
                    : current?.online;
            const total = typeof data.member_count === "number" ? data.member_count : current?.total;
            counts.set(guildId, { online, total });
            activeGuildId = guildId;
            refreshLabel();
        },
        ONLINE_GUILD_MEMBER_COUNT_UPDATE(data) {
            const guildId = data?.guild_id ?? data?.guildId;
            if (!guildId || typeof data?.count !== "number") return;
            const current = counts.get(guildId);
            counts.set(guildId, { online: data.count, total: current?.total });
            if (guildId === activeGuildId) refreshLabel();
        },
        GUILD_UPDATE(data) {
            if (data?.id === activeGuildId) refreshLabel();
        },
        GUILD_MEMBER_ADD(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const current = counts.get(guildId);
            if (typeof current?.total === "number") {
                counts.set(guildId, { online: current.online, total: current.total + 1 });
                if (guildId === activeGuildId) refreshLabel();
            }
        },
        GUILD_MEMBER_REMOVE(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const current = counts.get(guildId);
            if (typeof current?.total === "number") {
                counts.set(guildId, { online: current.online, total: Math.max(0, current.total - 1) });
                if (guildId === activeGuildId) refreshLabel();
            }
        },
        VOICE_STATE_UPDATE(data) {
            if (data?.guild_id === activeGuildId && settings.store.voiceActivity) refreshLabel();
        },
        GUILD_DELETE(data) {
            counts.delete(data?.id);
            if (data?.id === activeGuildId) {
                activeGuildId = undefined;
                if (hasMemberListSlot) {
                    ui.memberList.update("member-count", { label: "Member Count", node: detailsButton });
                }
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
