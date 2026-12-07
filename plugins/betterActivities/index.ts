const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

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

function getFormattedActivities(userId: string): string[] {
    const pres = userId ? stores.presence(userId) : undefined;
    let acts: any[] = Array.isArray(pres?.activities) ? [...pres.activities] : [];
    if (!acts.length && userId && userId === String(stores.me()?.id ?? "")) {
        const selfStatus = stores.status();
        if (Array.isArray(selfStatus?.activities)) acts = [...selfStatus.activities];
    }
    if (settings.store.removeGameActivityStatus) {
        acts = acts.filter(a => Number(a?.type) !== 0);
    }
    if (settings.store.specialFirst) {
        const isSpecial = (a: any) => {
            const name = String(a?.name ?? "").toLowerCase();
            return name === "spotify" || name === "twitch" || Number(a?.type) === 1 || Number(a?.type) === 2;
        };
        acts.sort((a, b) => Number(isSpecial(b)) - Number(isSpecial(a)));
    }
    return acts.map(a => `• ${a.name}${a.details ? ` — ${a.details}` : ""}${a.state ? ` (${a.state})` : ""}`);
}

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
            cleanups.push(
                ui.memberList.add("better-activities", {
                    icon: "icons/Activities.svg",
                    label: "Activity Icons",
                    iconSize: settings.store.iconSize,
                    onClick(event) {
                        const userId = event.userId || stores.me()?.id || "";
                        const user = userId ? stores.user(userId) : undefined;
                        const displayName = user?.global_name || user?.username || userId || "User";
                        const lines = getFormattedActivities(userId);
                        ui.memberList.update("better-activities", { iconSize: settings.store.iconSize });
                        if (!lines.length) {
                            native.showToast?.(`No active activities cached for ${displayName}.`, "info");
                            return;
                        }
                        ui.modals.alert(`Activities — ${displayName}`, lines.join("\n"));
                    },
                }),
            );
        }
        if (settings.store.userPopout) {
            cleanups.push(
                ui.profileSections.add("better-activities", {
                    icon: "icons/Activities.svg",
                    label: "All Activities",
                    style: settings.store.allActivitiesStyle,
                    onClick(event) {
                        const userId = event.userId || stores.me()?.id || "";
                        const user = userId ? stores.user(userId) : undefined;
                        const displayName = user?.global_name || user?.username || userId || "User";
                        const lines = getFormattedActivities(userId);
                        const nextStyle = settings.store.allActivitiesStyle === "list" ? "carousel" : "list";
                        ui.modals.confirm({
                            title: `All Activities — ${displayName}`,
                            body: [
                                lines.length ? lines.join("\n") : `No active activities cached for ${displayName}.`,
                                `\nCurrent layout: ${settings.store.allActivitiesStyle || "carousel"}`,
                            ].join("\n"),
                            confirmText: `Switch to ${nextStyle === "list" ? "List" : "Carousel"}`,
                            onConfirm() {
                                settings.store.allActivitiesStyle = nextStyle;
                                ui.profileSections.update("better-activities", { style: nextStyle });
                                native.showToast?.(`BetterActivities style set to ${nextStyle}.`, "info");
                            },
                        });
                    },
                }),
            );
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
                const lines = getFormattedActivities(userId);
                if (!lines.length) {
                    messages.sendBotMessage(ctx.channelId, `No active activities cached for ${userId || "?"}.`);
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Activities for ${userId}:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
