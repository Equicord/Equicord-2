const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const settings = definePluginSettings({
    memberList: {
        type: OptionType.BOOLEAN,
        description: "Show activity icons in the member list",
        default: true,
        restartNeeded: true,
    },
    iconSize: {
        type: OptionType.SLIDER,
        description: "Size of the activity icons",
        markers: [10, 15, 20],
        default: 15,
    },
    specialFirst: {
        type: OptionType.BOOLEAN,
        description: "Show special activities first (Currently Spotify and Twitch)",
        default: true,
        restartNeeded: false,
    },
    renderGifs: {
        type: OptionType.BOOLEAN,
        description: "Allow rendering GIFs",
        default: true,
        restartNeeded: false,
    },
    removeGameActivityStatus: {
        type: OptionType.BOOLEAN,
        description: "Remove game activity icon and status",
        default: false,
        restartNeeded: true,
    },
    divider: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "divider" };
        },
    },
    userPopout: {
        type: OptionType.BOOLEAN,
        description: "Show all activities in the profile popout/sidebar",
        default: true,
        restartNeeded: true,
    },
    hideTooltip: {
        type: OptionType.BOOLEAN,
        description: "Hides activities in various places",
        default: true,
    },
    allActivitiesStyle: {
        type: OptionType.SELECT,
        description: "Style for showing all activities",
        options: [
            { default: true, label: "Carousel", value: "carousel" },
            { label: "List", value: "list" },
        ],
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "BetterActivities",
    description: "Shows activity icons in the member list and allows showing all activities",
    tags: ["Activity"],
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "ArjixWasTaken", id: "674710789138939916" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        if (settings.store.memberList) {
            cleanups.push(ui.memberList.add("better-activities", { label: "Activity Icons", iconSize: settings.store.iconSize }));
        }
        if (settings.store.userPopout) {
            cleanups.push(ui.profileSections.add("better-activities", { label: "All Activities", style: settings.store.allActivitiesStyle }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "activities",
            description: "List all active presence activities for a user",
            usage: "/activities [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const pres = userId ? stores.presence(userId) : undefined;
                const acts: any[] = Array.isArray(pres?.activities) ? pres.activities : [];
                if (!acts.length) {
                    messages.sendBotMessage(ctx.channelId, `No active activities cached for ${userId || "?"}.`);
                    return { cancel: true };
                }
                const lines = acts.map(a => `• ${a.name}${a.details ? ` — ${a.details}` : ""}${a.state ? ` (${a.state})` : ""}`);
                messages.sendBotMessage(ctx.channelId, `Activities for ${userId}:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
