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
    },
});

let removeSlot: (() => void) | null = null;
let lastGuildId = "";

function refreshLabel(guildId?: string): void {
    if (!removeSlot) return;
    if (guildId) lastGuildId = guildId;
    const guilds = stores.guilds();
    const g = (lastGuildId && stores.guild(lastGuildId)) || guilds[0];
    if (!g) return;
    const total = g.member_count ?? (Array.isArray(g.members) ? g.members.length : 0);
    let inVoice = 0;
    if (settings.store.voiceActivity && g.id) {
        for (const ch of stores.channels(String(g.id))) {
            if (ch?.id && (Number(ch.type) === 2 || Number(ch.type) === 13)) {
                inVoice += stores.voiceChannelUsers(String(ch.id)).length;
            }
        }
    }
    const label = settings.store.voiceActivity && inVoice > 0
        ? `${total} • ${inVoice} VC`
        : `${total} Members`;
    ui.memberList.update("member-count", { label });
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
            removeSlot = ui.memberList.add("member-count", {
                label: "Member Count",
                voiceActivity: settings.store.voiceActivity,
                onClick(event) {
                    if (event.guildId) refreshLabel(event.guildId);
                    const guilds = stores.guilds();
                    const lines = guilds.slice(0, 15).map((g: any) => {
                        const total = g.member_count ?? (Array.isArray(g.members) ? g.members.length : 0);
                        let inVoice = 0;
                        if (settings.store.voiceActivity && g.id) {
                            for (const ch of stores.channels(String(g.id))) {
                                if (ch?.id && (Number(ch.type) === 2 || Number(ch.type) === 13)) {
                                    inVoice += stores.voiceChannelUsers(String(ch.id)).length;
                                }
                            }
                        }
                        const voice = settings.store.voiceActivity && inVoice > 0 ? ` (${inVoice} in voice)` : "";
                        return `${g.name || g.id}: ${total} members${voice}`;
                    });
                    ui.modals.alert(
                        "Member Counts",
                        lines.length ? lines.join("\n") : "No cached servers yet.",
                    );
                },
            });
            refreshLabel();
        }
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        lastGuildId = "";
    },

    gateway: {
        READY() { refreshLabel(); },
        GUILD_CREATE(d: any) { refreshLabel(d?.id ? String(d.id) : undefined); },
        GUILD_MEMBER_ADD(d: any) { refreshLabel(d?.guild_id ? String(d.guild_id) : undefined); },
        GUILD_MEMBER_REMOVE(d: any) { refreshLabel(d?.guild_id ? String(d.guild_id) : undefined); },
        VOICE_STATE_UPDATE(d: any) { refreshLabel(d?.guild_id ? String(d.guild_id) : undefined); },
    },

    commands: [
        {
            name: "membercount",
            description: "Show total, cached online, and in-voice member counts for a server",
            usage: "/membercount [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /membercount [guildId]");
                    return { cancel: true };
                }
                const total = guild.member_count ?? (Array.isArray(guild.members) ? guild.members.length : 0);
                const channels = stores.channels(guildId);
                let inVoice = 0;
                for (const ch of channels) {
                    if (ch?.id && (Number(ch.type) === 2 || Number(ch.type) === 13)) {
                        inVoice += stores.voiceChannelUsers(String(ch.id)).length;
                    }
                }
                const voiceText = settings.store.voiceActivity ? ` | In Voice: ${inVoice}` : "";
                messages.sendBotMessage(ctx.channelId, `${guild.name || guildId} — Members: ${total}${voiceText}`);
                return { cancel: true };
            },
        },
    ],
});
