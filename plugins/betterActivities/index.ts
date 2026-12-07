const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const SLOT_ID = "better-activities";
const ACTIVITY_TYPE_LABELS: Record<number, string> = {
    0: "Playing",
    1: "Streaming",
    2: "Listening to",
    3: "Watching",
    5: "Competing in",
};

let running = false;
let removeMemberSlot: (() => void) | null = null;
let removeProfileSlot: (() => void) | null = null;

function getFormattedActivities(userId: string, skipBots = false): string[] {
    if (skipBots && userId && stores.user(userId)?.bot) return [];
    const pres = userId ? stores.presence(userId) : undefined;
    let acts: any[] = Array.isArray(pres?.activities) ? [...pres.activities] : [];
    if (!acts.length && userId && userId === String(stores.me()?.id ?? "")) {
        const selfStatus = stores.status();
        if (Array.isArray(selfStatus?.activities)) acts = [...selfStatus.activities];
    }
    // Upstream excludes Custom Status (type 4) from activity icons and popout activity lists
    acts = acts.filter(a => a != null && Number(a.type) !== 4);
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
    return acts.map(a => {
        const prefix = ACTIVITY_TYPE_LABELS[Number(a?.type)] ?? "";
        const title = prefix ? `${prefix} ${a.name}` : String(a.name ?? "Activity");
        return `• ${title}${a.details ? ` — ${a.details}` : ""}${a.state ? ` (${a.state})` : ""}`;
    });
}

function syncSlots(): void {
    removeMemberSlot?.();
    removeMemberSlot = null;
    removeProfileSlot?.();
    removeProfileSlot = null;

    if (!running) return;

    if (settings.store.memberList) {
        removeMemberSlot = ui.memberList.add(SLOT_ID, {
            icon: "icons/Activities.svg",
            tooltip: "Show Activity Icons",
            label: "Activity Icons",
            active: true,
            color: "default",
            iconSize: settings.store.iconSize,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const user = userId ? stores.user(userId) : undefined;
                const displayName = user?.global_name || user?.username || userId || "User";
                const lines = getFormattedActivities(userId, true);
                ui.memberList.update(SLOT_ID, { iconSize: settings.store.iconSize });
                if (!lines.length) {
                    native.showToast?.(`No active activities cached for ${displayName}.`, "info");
                    return;
                }
                ui.modals.alert(`Activities — ${displayName}`, lines.join("\n"));
            },
        });
    }

    if (settings.store.userPopout) {
        removeProfileSlot = ui.profileSections.add(SLOT_ID, {
            icon: "icons/Activities.svg",
            tooltip: `All Activities (${settings.store.allActivitiesStyle})`,
            label: "All Activities",
            active: true,
            color: "brand",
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
                        ui.profileSections.update(SLOT_ID, {
                            tooltip: `All Activities (${nextStyle})`,
                            style: nextStyle,
                        });
                        native.showToast?.(`BetterActivities style set to ${nextStyle}.`, "info");
                    },
                });
            },
        });
    }
}

const settings = definePluginSettings({
    memberList: {
        type: OptionType.BOOLEAN,
        description: "Show activity icons in the member list",
        default: true,
        restartNeeded: true,
        onChange: syncSlots,
    },
    iconSize: {
        type: OptionType.SLIDER,
        description: "Size of the activity icons",
        markers: [10, 15, 20],
        default: 15,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { iconSize: val });
        },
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
        onChange: syncSlots,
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
        onChange(val) {
            ui.profileSections.update(SLOT_ID, {
                tooltip: `All Activities (${val})`,
                style: val,
            });
        },
    },
});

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
        running = true;
        syncSlots();
    },

    stop() {
        running = false;
        syncSlots();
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
