const { OptionType, definePlugin, definePluginSettings } = equicord;

const VIEW_CHANNEL = 1n << 10n;

const settings = definePluginSettings({
    channelFilter: {
        description: "Which hidden channels to show. Other hidden channels only show their name and topic if Discord didn't hide them, but in voice channels you can still see who's connected.",
        type: OptionType.SELECT,
        options: [
            { label: "All hidden channels", value: 0, default: true },
            { label: "Only voice and stage channels", value: 1 },
            { label: "Only voice and stage channels with users connected", value: 2 },
        ],
        restartNeeded: true,
    },
    channelStyle: {
        description: "The style used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Classic", value: 0, default: true },
            { label: "Muted", value: 1 },
        ],
        restartNeeded: true,
    },
    showMode: {
        description: "The mode used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Lock Icon replacing channel icon", value: 0, default: true },
            { label: "Eye icon on the right", value: 1 },
            { label: "Lock icon on the right", value: 2 },
        ],
        restartNeeded: true,
    },
});

function revealChannel(ch: Record<string, any>, occupiedChannels?: Set<string>): boolean {
    if (!ch || !Array.isArray(ch.permission_overwrites)) return false;
    const isVoice = ch.type === 2 || ch.type === 13;
    const filter = Number(settings.store.channelFilter) || 0;
    if (filter === 1 && !isVoice) return false;
    if (filter === 2 && (!isVoice || !occupiedChannels?.has(String(ch.id)))) return false;

    let wasHidden = false;
    for (const ow of ch.permission_overwrites) {
        if (!ow) continue;
        try {
            const deny = BigInt(ow.deny ?? "0");
            if ((deny & VIEW_CHANNEL) !== 0n) {
                ow.deny = (deny & ~VIEW_CHANNEL).toString();
                wasHidden = true;
            }
        } catch {}
    }
    if (wasHidden && typeof ch.name === "string" && !ch.name.includes("🔒")) {
        const mode = Number(settings.store.showMode) || 0;
        ch.name = mode === 0 ? `🔒-${ch.name}` : mode === 1 ? `${ch.name}-👁` : `${ch.name}-🔒`;
    }
    return wasHidden;
}

function patchGuild(g: Record<string, any>): boolean {
    if (!Array.isArray(g?.channels)) return false;
    const occupied = new Set<string>();
    if (Array.isArray(g.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.channel_id === "string") occupied.add(vs.channel_id);
        }
    }
    let changed = false;
    for (const ch of g.channels) {
        if (revealChannel(ch, occupied)) changed = true;
    }
    return changed;
}

definePlugin({
    name: "ShowHiddenChannels",
    description: "Shows hidden channels. Discord heavily limited this functionality. More info in the plugin settings.",
    authors: [
        { name: "BigDuck", id: "1024588272623681609" },
        { name: "Average React Enjoyer", id: "1004904120056029256" },
        { name: "D3SOX", id: "201052085641281538" },
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "rini", id: "0" },
        { name: "Oggetto", id: "619203349954166804" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            let changed = false;
            for (const g of data.guilds) {
                if (patchGuild(g)) changed = true;
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (patchGuild(g)) return g;
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            if (revealChannel(ch)) return ch;
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            if (revealChannel(ch)) return ch;
        },
    },
});
